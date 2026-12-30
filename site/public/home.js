import { THEMES, ICONS } from "./data.js";

const $ = (s, of = document) => of.querySelector(s);
const el = (tag, props = {}, ...kids) => {
  const e = Object.assign(document.createElement(tag), props);
  e.append(...kids);
  return e;
};
const icon = (name) => `<svg class="i" viewBox="0 0 15 15" aria-hidden="true">${ICONS[name]}</svg>`;
const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
const rgb = (h) => [1, 3, 5].map((i) => parseInt(h.slice(i, i + 2), 16));
const mix = (a, b, t) => rgb(a).map((x, i) => x + (rgb(b)[i] - x) * t);
const css = (c) => `rgb(${c.map(Math.round).join(" ")})`;
const bayer = (x, y) => {
  let v = 0;
  for (let k = 0; k < 3; k++) {
    const a = (x >> k) & 1, b = (y >> k) & 1;
    v |= ((a ^ b) * 2 + b) << (2 * (2 - k));
  }
  return (v + 0.5) / 64;
};
const clamp = (x, lo = 0, hi = 1) => Math.min(hi, Math.max(lo, x));
const smooth = (a, b, x) => { const t = clamp((x - a) / (b - a)); return t * t * (3 - 2 * t); };

// ---- themes: nine colours, and the rest worked out from them as the app does (ui.json "derive") ----
const NAMES = ["ground", "ink", "accent", "red", "green", "yellow", "blue", "magenta", "cyan"];
let worn;
let cook;
fetch("brand/scute-cook.svg").then((r) => r.text()).then((t) => { cook = t; mark(); });

function mark() {
  if (!cook || !worn) return;
  if (worn === THEMES[0]) { $("#mark").innerHTML = '<img src="brand/scute.svg" width="32" height="32" alt="">'; return; }
  const t = Object.fromEntries(NAMES.map((n, i) => [n, worn[i + 1]]));
  const fill = { top: mix(t.ground, "#ffffff", 0.07), bottom: mix(t.ground, "#000000", 0.12), first: mix(t.accent, t.ink, 0.25),
    second: rgb(t.accent), third: mix(t.accent, t.magenta, 0.7), cursor: rgb(t.ink) };
  $("#mark").innerHTML = cook.replace(/\{(\w+)\}/g, (_, n) => css(fill[n]));
  $("#mark svg").setAttribute("aria-hidden", "true");
}

function wear(theme) {
  worn = theme;
  const [, ground, ink] = theme;
  const set = (k, v) => document.documentElement.style.setProperty(k, v);
  NAMES.forEach((n, i) => set(`--${n}`, theme[i + 1]));
  const light = rgb(ground).reduce((a, b) => a + b) > 380;
  const frame = mix(ground, ink, light ? 0.125 : 0.1);
  set("--frame", css(frame));
  set("--ink2", css(mix(ink, ground, light ? 0.26 : 0.32)));
  document.documentElement.style.colorScheme = light ? "light" : "dark";
  for (const b of document.querySelectorAll(".wall button")) b.setAttribute("aria-pressed", b.dataset.name === theme[0]);
  mark();
  field.wear(frame, rgb(ground), rgb(theme[3]), light);
}

// ---- the field: Scute's own frame shader (frame.wgsl), one texel for each block ----
const field = (() => {
  const canvas = $("#field");
  const gl = canvas.getContext("webgl2", { antialias: false, powerPreference: "low-power" });
  let tones = [];
  if (!gl) return { wear() {} };
  const VERT = "#version 300 es\nin vec2 p;void main(){gl_Position=vec4(p,0.,1.);}";
  const FRAG = `#version 300 es
  precision highp float;precision highp int;
  uniform vec2 size;uniform float unit,time;uniform vec3 top,bottom,dots,glyphs;uniform vec2 light;out vec4 o;
  const uint G[10]=uint[10](0u,4194304u,4194432u,14336u,459200u,145536u,4897444u,11512810u,20288345u,520838702u);
  const vec2 CELL=vec2(6.,8.);
  float hash(vec2 p){vec2 q=fract(p*vec2(.1031,.1030));vec2 r=q+dot(q,q.yx+33.33);return fract((r.x+r.y)*r.x);}
  float noise(vec2 p){vec2 i=floor(p),f=fract(p),u=f*f*f*(f*(f*6.-15.)+10.);
    return mix(mix(hash(i),hash(i+vec2(1,0)),u.x),mix(hash(i+vec2(0,1)),hash(i+vec2(1,1)),u.x),u.y);}
  float fbm(vec2 p){float s=0.,a=.5;mat2 m=mat2(.8,.6,-.6,.8);for(int i=0;i<5;i++){s+=a*noise(p);p=m*p*2.02+vec2(17.);a*=.5;}return s;}
  float cloud(vec2 at){float z=1./340.;vec2 p=at*z+vec2(time*3.*z,time*3.*z*.35);
    vec2 q=vec2(fbm(p+vec2(0.,time*.02)),fbm(p+vec2(5.2,1.3)));
    vec2 r=vec2(fbm(p+4.*q+vec2(1.7,9.2)),fbm(p+4.*q+vec2(8.3,2.8)-time*.015));return fbm(p+4.*r);}
  float bayer(uvec2 b){uint v=0u;for(uint k=0u;k<3u;k++){uint x=(b.x>>k)&1u,y=(b.y>>k)&1u;v|=((x^y)*2u+y)<<(2u*(2u-k));}return(float(v)+.5)/64.;}
  void main(){
    vec2 b=vec2(gl_FragCoord.x,size.y-gl_FragCoord.y);b=floor(b);vec2 uv=b/size;
    vec3 c=mix(top,bottom,uv.y)+light.x*(1.-uv.y)*(1.-.6*uv.x);vec2 m=uv*2.-1.;c*=1.-light.y*smoothstep(.5,1.6,dot(m,m));
    vec2 g=floor(b/2.),cell=floor(g/CELL),in_=g-cell*CELL;float d=cloud((cell+.5)*CELL*2.*unit);
    if(d>.56){float l=clamp((d-.56)/.44*1.6,0.,1.);uint k=G[uint(clamp(1.+l*9.,1.,9.))];
      if(in_.x<5.&&in_.y<6.){uint bit=uint(in_.y)*5u+(4u-uint(in_.x));if(((k>>bit)&1u)==1u)c=mix(c,glyphs,.2*(.55+.45*l));}
    }else{float e=clamp((cloud((b+.5)*unit)-.36)/.2,0.,1.)*.5;if(e>bayer(uvec2(b)&7u))c=mix(c,dots,.2);}
    o=vec4(c,1.);}`;
  const program = gl.createProgram();
  for (const [kind, text] of [[gl.VERTEX_SHADER, VERT], [gl.FRAGMENT_SHADER, FRAG]]) {
    const s = gl.createShader(kind);
    gl.shaderSource(s, text);
    gl.compileShader(s);
    if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) console.error(gl.getShaderInfoLog(s));
    gl.attachShader(program, s);
  }
  gl.linkProgram(program);
  gl.useProgram(program);
  gl.bindBuffer(gl.ARRAY_BUFFER, gl.createBuffer());
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 3, -1, -1, 3]), gl.STATIC_DRAW);
  const at = gl.getAttribLocation(program, "p");
  gl.enableVertexAttribArray(at);
  gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
  const u = (n) => gl.getUniformLocation(program, n);
  const spot = Object.fromEntries(["size", "unit", "time", "top", "bottom", "dots", "glyphs", "light"].map((n) => [n, u(n)]));
  const start = 40;
  let now = start;
  const draw = () => {
    if (!tones.length) return;
    const [top, bottom, dots, glyphs, light] = tones;
    gl.viewport(0, 0, canvas.width, canvas.height);
    gl.uniform2f(spot.size, canvas.width, canvas.height);
    gl.uniform1f(spot.time, now);
    for (const [n, c] of [["top", top], ["bottom", bottom], ["dots", dots], ["glyphs", glyphs]]) gl.uniform3fv(spot[n], c.map((x) => x / 255));
    gl.uniform2fv(spot.light, light);
    gl.drawArrays(gl.TRIANGLES, 0, 3);
  };
  const fit = () => {
    const unit = Math.max(Math.round(devicePixelRatio), 1) / devicePixelRatio;
    canvas.width = Math.ceil(innerWidth / unit);
    canvas.height = Math.ceil(innerHeight / unit);
    canvas.style.width = `${canvas.width * unit}px`;
    canvas.style.height = `${canvas.height * unit}px`;
    gl.uniform1f(spot.unit, unit);
    draw();
  };
  addEventListener("resize", fit);
  // The size waits for the first theme: nothing is drawn before it.
  requestAnimationFrame(fit);
  if (!still) setInterval(() => { if (!document.hidden) { now = start + performance.now() / 1000; draw(); } }, 1000 / 12);
  return {
    wear(frame, ground, tone, light) {
      const blend = (a, b, t) => a.map((x, i) => x + (b[i] - x) * t);
      tones = [frame, blend(frame, ground, 0.65), blend(frame, tone, 0.6), blend(tone, ground, 0.2), light ? [0, 0.05] : [0.03, 0.24]];
      draw();
    },
  };
})();

// ---- the pictures: drawn here, in the few colours of a dithered film ----
const DUSK = ["#141026", "#2b1b47", "#5b2a5e", "#a8425f", "#e8775a", "#ffc27a", "#fff0c9"].map(rgb);
const hash = (n) => { const x = Math.sin(n * 127.1) * 43758.5453; return x - Math.floor(x); };
const wave = (x, seed) => { const i = Math.floor(x), f = x - i, s = f * f * (3 - 2 * f); return hash(i + seed) * (1 - s) + hash(i + 1 + seed) * s; };
const ridge = (x, seed) => wave(x, seed) * 0.6 + wave(x * 2.3, seed + 9) * 0.28 + wave(x * 6.1, seed + 21) * 0.12;

// Fills a canvas from a tone (0 to 1 over DUSK) at each point, dithered between neighbours.
function paint(canvas, tone) {
  const { width: w, height: h } = canvas, ctx = canvas.getContext("2d"), image = ctx.createImageData(w, h);
  for (let x = 0; x < w; x++) {
    const column = tone(x / w);
    for (let y = 0; y < h; y++) {
      const v = clamp(column(y / h, x, y)) * (DUSK.length - 1), low = Math.floor(v);
      const c = DUSK[Math.min(low + (v - low > bayer(x & 7, y & 7) ? 1 : 0), DUSK.length - 1)], i = 4 * (y * w + x);
      image.data.set([c[0], c[1], c[2], 255], i);
    }
  }
  ctx.putImageData(image, 0, 0);
}

// A minute and a half over some hills, as the sun goes down.
const LENGTH = 96;
function hills(t) {
  const far = t / LENGTH, sun = [0.62 - far * 0.1, 0.28 + far * 0.42];
  const layers = [[0.5, 1.6, 0.18, 0.42, 3], [0.6, 2.4, 0.2, 0.27, 17], [0.74, 3.1, 0.22, 0.13, 31], [0.88, 4.2, 0.2, 0.02, 47]];
  return (x) => {
    const tops = layers.map(([base, zoom, high, , seed], k) => base - ridge(x * zoom + t * 0.012 * (k + 1) ** 1.6, seed) * high + high * 0.4);
    return (y, px, py) => {
      for (let k = layers.length - 1; k >= 0; k--) if (y > tops[k]) return layers[k][3] * (1 - far * 0.45) + (k < 3 ? (y - tops[k]) * -0.25 : 0) + (y - tops[k] < 0.006 ? 0.08 : 0);
      const d = Math.hypot((x - sun[0]) * 1.78, y - sun[1]);
      if (d < 0.085) return 0.99 - smooth(0.02, 0.085, d) * 0.08;
      const sky = 0.3 + y * 0.72 - far * 0.32 + 0.3 * Math.exp(-d * 4.2);
      const star = far > 0.45 && y < 0.4 && hash(px * 13.7 + py * 91.3) > 0.9975 ? (far - 0.45) * 1.6 : 0;
      return Math.min(sky - (0.5 - y) * 0.18, 0.9) + star;
    };
  };
}

// Dunes, for the picture.
const dunes = () => (x) => {
  const crest = [0.42, 0.56, 0.74].map((b, k) => b + Math.sin(x * (3 + k * 1.3) + k * 2.1) * 0.07 + Math.sin(x * 9 + k) * 0.012);
  return (y) => {
    for (let k = 2; k >= 0; k--) if (y > crest[k]) {
      const lit = Math.cos(x * (3 + k * 1.3) + k * 2.1), down = y - crest[k];
      return clamp(0.52 + lit * 0.26 - down * 1.1 + Math.sin(down * 190 + x * 26) * 0.025 + k * 0.05, 0.08, 0.95);
    }
    return 0.42 + y * 0.9 + 0.2 * Math.exp(-Math.hypot((x - 0.24) * 1.6, y - 0.36) * 5);
  };
};

// ---- the window ----
const clock = (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}`;
const PLANETS = [["Mercury", 4879, 0], ["Venus", 12104, 0], ["Earth", 12756, 1], ["Mars", 6792, 2], ["Jupiter", 142984, 95], ["Saturn", 120536, 274], ["Uranus", 51118, 28], ["Neptune", 49528, 16]];
const COLUMNS = ["name", "diameter", "moons"];

let showing;
const command = { words: "", flag: "" };

// The command as it is now; the changed end lights up.
function say(words, flag, fresh) {
  Object.assign(command, { words, flag });
  const line = $(".shell .now");
  line.replaceChildren(el("span", { className: "do", textContent: "scee" }), ` ${words} `, el("mark", { textContent: flag }));
  if (!fresh) return;
  const m = $("mark", line);
  m.classList.add("fresh");
  requestAnimationFrame(() => requestAnimationFrame(() => m.classList.remove("fresh")));
}

const slide = (props, heard) => {
  const input = el("input", { type: "range", ...props });
  const fill = () => input.style.setProperty("--at", `${((input.value - input.min) / (input.max - input.min)) * 100}%`);
  input.addEventListener("input", () => { fill(); heard(+input.value); });
  fill();
  return { input, put(v) { input.value = v; fill(); } };
};

// Each shows itself in the stage and returns how to stop.
const SHOWS = [
  { tab: "Film", icon: "play", file: "ridge.webm", open(stage) {
    let t = 8, playing = !still, held = false, last = performance.now();
    const canvas = el("canvas", { width: 384, height: 216 });
    canvas.setAttribute("role", "img");
    canvas.setAttribute("aria-label", "A film of hills at sunset");
    const out = el("output", { textContent: clock(t) });
    const bar = slide({ min: 0, max: LENGTH, step: 1, value: t, ariaLabel: "Where the film is" }, (v) => { held = true; go(v); });
    const go = (v) => { t = v; out.textContent = clock(t); paint(canvas, hills(t)); say("ridge.webm", `--at ${clock(t)}`, true); };
    const play = el("button", { type: "button", className: "round" });
    const press = () => { play.innerHTML = icon(playing ? "pause" : "play"); play.ariaLabel = playing ? "Pause" : "Play"; };
    play.addEventListener("click", () => { playing = !playing; press(); });
    press();
    stage.append(canvas, el("div", { className: "tools" }, play, bar.input, out));
    say("ridge.webm", `--at ${clock(t)}`);
    paint(canvas, hills(t));
    const tick = setInterval(() => {
      const now = performance.now(), by = (now - last) / 1000;
      last = now;
      if (!playing || document.hidden || stage.getBoundingClientRect().bottom < 0) return;
      t = (t + by) % LENGTH;
      bar.put(t);
      out.textContent = clock(t);
      paint(canvas, hills(t));
    }, 1000 / 12);
    // Once, by itself: the bar goes ahead and the command with it. A hand on it takes over.
    const steps = [];
    if (!still && !SHOWS.shown) for (let k = 0; k <= 30; k++) steps.push(setTimeout(() => {
      if (held) return;
      const e = k / 30, at = 10 + 44 * (e < 0.5 ? 2 * e * e : 1 - (2 - 2 * e) ** 2 / 2);
      bar.put(at);
      go(Math.round(at));
    }, 1600 + k * 50));
    SHOWS.shown = true;
    return () => { clearInterval(tick); steps.forEach(clearTimeout); };
  } },
  { tab: "Picture", icon: "picture", file: "dunes.jpg", open(stage) {
    const canvas = el("canvas", { width: 480, height: 320 }), shade = el("div", { className: "shade" }), out = el("output", { textContent: "0" });
    canvas.setAttribute("role", "img");
    canvas.setAttribute("aria-label", "Sand dunes in low light");
    paint(canvas, dunes());
    const light = slide({ min: -50, max: 50, step: 1, value: 0, ariaLabel: "Light" }, (v) => {
      out.textContent = v;
      shade.style.background = v < 0 ? "#000" : "#fff";
      shade.style.opacity = Math.abs(v) / 50 * 0.5;
      say("dunes.jpg", v ? `--light ${v}` : "", true);
    });
    stage.append(canvas, shade, el("div", { className: "tools" }, el("span", { textContent: "Light" }), light.input, out));
    say("dunes.jpg", "");
  } },
  { tab: "Table", icon: "filter", file: "planets.csv", open(stage) {
    let by = "";
    const box = el("div", { className: "scroll" });
    const draw = () => {
      const column = COLUMNS.indexOf(by.replace("-", "")), down = by.startsWith("-") ? -1 : 1;
      const rows = column < 0 ? PLANETS : [...PLANETS].sort((a, b) => (a[column] > b[column] ? 1 : a[column] < b[column] ? -1 : 0) * down);
      const table = el("table", { className: "sorts" });
      const top = table.createTHead().insertRow();
      COLUMNS.forEach((name, i) => {
        const press = el("button", { type: "button", textContent: name });
        press.addEventListener("click", () => {
          by = by === name ? `-${name}` : name;
          draw();
          $(`th:nth-child(${i + 1}) button`, box).focus({ preventScroll: true });
          say("planets.csv", `--sort ${by}`, true);
        });
        const th = el("th", { scope: "col" }, press);
        if (i === column) th.setAttribute("aria-sort", down > 0 ? "ascending" : "descending");
        top.append(th);
      });
      const body = table.createTBody();
      for (const row of rows) { const r = body.insertRow(); for (const v of row) r.insertCell().textContent = typeof v === "number" ? v.toLocaleString("en") : v; }
      box.replaceChildren(table);
    };
    draw();
    stage.append(box);
    say("planets.csv", "");
  } },
];

function show(i) {
  showing?.stop?.();
  const s = SHOWS[i], stage = el("div", { className: "stage" });
  $(".shell").innerHTML = `<div><span class="seg">~/trip</span><span class="do">ls</span></div><div class="files">dunes.jpg    notes.md    planets.csv    ridge.webm</div><div><span class="seg">~/trip</span><span class="now"></span></div><div><span class="seg">~/trip</span><span class="caret"></span></div>`;
  const head = el("div", { className: "head" });
  head.innerHTML = icon(s.icon);
  head.append(s.file);
  $(".aside").replaceChildren(head, stage);
  showing = { i, stop: s.open(stage) };
  const buttons = [...document.querySelectorAll(".tabs button")];
  buttons.forEach((b, k) => { b.setAttribute("aria-selected", k === i); b.tabIndex = k === i ? 0 : -1; });
  pill();
}
function pill() {
  const on = $(".tabs button[aria-selected=true]");
  if (!on) return;
  $(".pill").style.width = `${on.offsetWidth}px`;
  $(".pill").style.transform = `translateX(${on.offsetLeft}px)`;
}
SHOWS.forEach((s, i) => {
  const b = el("button", { type: "button" });
  b.setAttribute("role", "tab");
  b.setAttribute("aria-controls", "shown");
  b.innerHTML = `${icon(s.icon)}<span>${s.tab}</span>`;
  b.addEventListener("click", () => showing.i === i || show(i));
  b.addEventListener("keydown", (ev) => {
    const to = { ArrowRight: i + 1, ArrowLeft: i - 1 }[ev.key];
    if (to === undefined) return;
    const next = (to + SHOWS.length) % SHOWS.length;
    show(next);
    document.querySelectorAll(".tabs button")[next].focus();
  });
  $(".tabs").append(b);
});
addEventListener("resize", pill);

// ---- themes on the page ----
const wall = $(".wall");
wall.classList.add("few");
for (const theme of THEMES) {
  const [name, ground, ink, accent, ...rest] = theme;
  const b = el("button", { type: "button" }, el("b", { textContent: name[0].toUpperCase() + name.slice(1) }));
  b.dataset.name = name;
  b.style.cssText = `--g:${ground};--k:${ink};--a:${accent}`;
  for (const widths of [[3, 5, 2], [2, 3, 4]]) {
    const row = el("i");
    widths.forEach((w, k) => row.append(Object.assign(el("s"), { style: `flex:${w};background:${rest[(k + (widths[0] === 2 ? 3 : 0)) % rest.length]}` })));
    row.append(Object.assign(el("s"), { style: "flex:3" }));
    b.append(row);
  }
  b.addEventListener("click", () => wear(theme));
  wall.append(b);
}
$("#all").addEventListener("click", (ev) => {
  const few = wall.classList.toggle("few");
  ev.target.textContent = few ? `Show all ${THEMES.length}` : "Show fewer";
});

// ---- splits ----
const MOST = 6;
const splits = $(".splits");
const count = () => splits.querySelectorAll("div:not(.gone)").length;
function pane(after) {
  const p = el("div");
  const split = el("button", { type: "button", ariaLabel: "Split right", innerHTML: icon("split-right") });
  const shut = el("button", { type: "button", ariaLabel: "Close pane", innerHTML: icon("x") });
  split.addEventListener("click", () => { pane(p); });
  shut.addEventListener("click", () => { p.classList.add("gone"); allow(); setTimeout(() => p.remove(), still ? 0 : 340); });
  p.append(split, shut);
  if (after) {
    p.classList.add("gone");
    after.after(p);
    p.getBoundingClientRect();
    p.classList.remove("gone");
  } else splits.append(p);
  allow();
}
function allow() {
  const n = count();
  for (const p of splits.children) { p.children[0].disabled = n >= MOST; p.children[1].disabled = n <= 1; }
}
pane(); pane(); pane();

// ---- the visitor's system: one choice for the install line and the keys ----
const SYSTEMS = [
  { name: "Linux", line: "curl -fsSL https://scute.skink.cc/install.sh | sh", mod: "Ctrl+Shift", alt: "Ctrl+Shift+Alt" },
  { name: "macOS", line: "curl -fsSL https://scute.skink.cc/install.sh | sh", mod: "Cmd", alt: "Cmd+Shift" },
  { name: "Windows", line: "irm https://scute.skink.cc/install.ps1 | iex", mod: "Ctrl+Shift", alt: "Ctrl+Shift+Alt" },
];
const KEYS = [["Find a command", "mod", "K"], ["Settings", "mod", "E"], ["New tab", "mod", "T"], ["Close tab", "mod", "W"], ["Split right", "mod", "D"], ["Split down", "alt", "D"],
  ["Next pane", "mod", "]"], ["Zoom pane", "alt", "Enter"], ["Find", "mod", "F"], ["Previous prompt", "mod", "Up"], ["Next agent waiting", "mod", "J"], ["Next theme", "mod", "Y"]];

function run(system) {
  for (const box of document.querySelectorAll("[data-install]")) {
    const pick = el("div", { className: "pick" });
    pick.setAttribute("role", "group");
    pick.setAttribute("aria-label", "Your system");
    SYSTEMS.forEach((s, i) => {
      const b = el("button", { type: "button", textContent: s.name });
      b.setAttribute("aria-pressed", s === system);
      b.addEventListener("click", () => { run(s); box.querySelectorAll(".pick button")[i].focus(); });
      pick.append(b);
    });
    const code = el("code", { textContent: system.line }), copy = el("button", { type: "button", textContent: "Copy" });
    copy.setAttribute("aria-live", "polite");
    copy.addEventListener("click", async () => {
      try { await navigator.clipboard.writeText(system.line); copy.textContent = "Copied"; }
      catch { getSelection().selectAllChildren(code); copy.textContent = "Selected"; }
      setTimeout(() => (copy.textContent = "Copy"), 2000);
    });
    box.replaceChildren(pick, el("div", { className: "line" }, code, copy));
  }
  $(".keys").replaceChildren(...KEYS.map(([does, mod, key]) => el("div", {}, el("dt", { textContent: does }), el("dd", { textContent: `${system[mod]}+${key}` }))));
}
const says = `${navigator.userAgentData?.platform || ""} ${navigator.platform} ${navigator.userAgent}`;
run(SYSTEMS[/win/i.test(says) && !/darwin/i.test(says) ? 2 : /mac|iphone|ipad/i.test(says) ? 1 : 0]);

wear(THEMES[0]);
show(0);
document.fonts?.ready.then(pill);
