#!/usr/bin/env python3
"""bench.py OUT.json: run inside a terminal (as its program), measures that terminal from its own pty.

Every test writes a payload and then asks "are you there?" (DSR, `ESC [ 5 n`); the clock stops at the answer, so all of
the payload has been read and parsed, not just buffered. `scripts/bench.sh` starts each terminal with it."""
import atexit, json, os, random, statistics, subprocess, sys, termios, time, tty

out, pid, t0 = sys.argv[1], int(sys.argv[2]), float(sys.argv[3])
fd = os.open("/dev/tty", os.O_RDWR)
old = termios.tcgetattr(fd)
tty.setraw(fd)
atexit.register(termios.tcsetattr, fd, termios.TCSADRAIN, old)


def put(b):
    b = memoryview(b)
    while b:
        b = b[os.write(fd, b[: 1 << 16]) :]


def ask():
    put(b"\x1b[5n")
    got = b""
    while not got.endswith(b"\x1b[0n"):
        got += os.read(fd, 1)


def tree():
    """The terminal's processes (not this one): the one started, its children, and Ptyxis's agent."""
    kids, names = {}, {}
    for p in filter(str.isdigit, os.listdir("/proc")):
        try:
            s = open(f"/proc/{p}/stat").read()
            env = open(f"/proc/{p}/environ", "rb").read()
        except OSError:
            continue
        name, rest = s[s.index("(") + 1 : s.rindex(")")], s[s.rindex(")") + 2 :].split()
        kids.setdefault(int(rest[1]), []).append(int(p))
        names[int(p)] = (name, int(rest[11]) + int(rest[12]), f"WAYLAND_DISPLAY={os.environ['BENCH_DISPLAY']}".encode() in env)
    todo, seen = [pid] + [p for p, (n, _, ours) in names.items() if n.startswith("ptyxis-agent") and ours], set()
    while todo:
        p = todo.pop()
        if p in seen or p == os.getpid() or p not in names:
            continue
        seen.add(p)
        todo += kids.get(p, [])
    return {p: names[p] for p in seen}


def memory():
    total = 0
    for p in tree():
        try:
            total += next(int(l.split()[1]) for l in open(f"/proc/{p}/smaps_rollup") if l.startswith("Pss:"))
        except (OSError, StopIteration):
            pass
    return round(total / 1024, 1)


def cpu():
    return sum(t for _, t, _ in tree().values()) / os.sysconf("SC_CLK_TCK")


def gpu(seconds):
    """Mean GPU share (shader time, %) and memory of the terminal's processes, from nvidia-smi; None without it."""
    try:
        rows = subprocess.run(["nvidia-smi", "pmon", "-c", str(seconds), "-s", "um"], capture_output=True, text=True).stdout
    except OSError:
        time.sleep(seconds)
        return None, None
    ours, share, mem = tree(), 0.0, 0
    for c in (l.split() for l in rows.splitlines() if not l.startswith("#")):
        if c[1].isdigit() and int(c[1]) in ours:
            share += float(c[3]) if c[3] != "-" else 0
            mem = max(mem, int(c[9]) if c[9] != "-" else 0)
    return round(share / seconds, 1), mem


ask()
res = {"start_ms": round((time.time() - t0) * 1000)}
time.sleep(8)  # shot.sh maximizes the window meanwhile
res["grid"] = list(os.get_terminal_size(fd))
res["memory_mb"] = memory()
a, t = cpu(), time.time()
res["idle_gpu_percent"], res["gpu_memory_mb"] = gpu(10)
res["idle_cpu_percent"] = round((cpu() - a) / (time.time() - t) * 100, 1)

rng = random.Random(1)
word = lambda: "".join(rng.choice("abcdefghijklmnopqrstuvwxyz") for _ in range(rng.randint(2, 9)))
line = lambda: " ".join(word() for _ in range(16))[:79]
colour = lambda: "".join(f"\x1b[38;2;{rng.randrange(256)};{rng.randrange(256)};{rng.randrange(256)}m{rng.choice('abcdef#@')}" for _ in range(79)) + "\x1b[0m"
wide = lambda: "".join(rng.choice("漢字仮名交文日本語中国한국어🚀😀é→λЖ") for _ in range(38))
cols, rows = os.get_terminal_size(fd)
frame = lambda: "\x1b[H" + "\r\n".join(f"\x1b[{rng.randrange(31, 37)}m{line()[:cols]}\x1b[K" for _ in range(rows))
MB = 1 << 20


def payload(make, size, sep="\r\n"):
    some = [make() for _ in range(400)]
    chunk = (sep.join(some) + sep).encode()
    return chunk * max(1, size // len(chunk))


TESTS = {
    "text": (payload(line, 40 * MB), b"", b""),
    "colours": (payload(colour, 40 * MB), b"", b""),
    "unicode": (payload(wide, 20 * MB), b"", b""),
    "full screen": (payload(frame, 20 * MB, ""), b"\x1b[?1049h", b"\x1b[?1049l"),
}
for name, (data, before, after) in TESTS.items():
    speeds = []
    for _ in range(5):
        put(before)
        ask()
        t = time.perf_counter()
        put(data)
        ask()
        speeds.append(len(data) / MB / (time.perf_counter() - t))
        put(after)
        time.sleep(0.3)
    res[name + " MB/s"] = round(statistics.median(speeds), 1)

trips = []
for _ in range(300):
    t = time.perf_counter()
    put(b"x\x08")
    ask()
    trips.append((time.perf_counter() - t) * 1000)
    time.sleep(0.01)
trips.sort()
res["reply ms median"], res["reply ms p99"] = round(trips[150], 2), round(trips[296], 2)
time.sleep(1)
res["memory_after_mb"] = memory()
termios.tcsetattr(fd, termios.TCSADRAIN, old)
json.dump(res, open(out, "w"), indent=1)
print(json.dumps(res, indent=1))
time.sleep(60)
