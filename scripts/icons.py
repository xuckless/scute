#!/usr/bin/env python3
"""Import program marks into data/programs/marks.json.

usage: scripts/icons.py <simple-icons package dir> <devicon package dir>

Fetch the pinned releases first (each into its own empty folder):
  https://registry.npmjs.org/simple-icons/-/simple-icons-16.41.0.tgz  (CC0-1.0; per-icon licences in its data)
  https://registry.npmjs.org/devicon/-/devicon-2.18.0.tgz              (MIT)

Every row is a program by its commands: the name a screen reader says, the mark (one-colour path data and its view
box), the brand colour, and where the mark came from under which licence. Marks are trademarks of their owners and are
shown only to say which program is running (NOTICE). A mark whose licence in the source data is not one we can ship is
skipped and listed.
"""
import json
import re
import sys
import xml.etree.ElementTree as ET
from pathlib import Path

SI_VERSION, DV_VERSION = "16.41.0", "2.18.0"
# Licences in simple-icons' data we can ship (none listed means the project's CC0). Anything else is skipped.
SHIPPABLE = {None, "CC0-1.0", "MIT", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC", "CC-BY-3.0", "CC-BY-4.0", "Unlicense"}

# Shells are left out: they wear our own glyph.
# commands (first is the name we key on) | sources tried in order (simple-icons slug, or dv:<devicon name>) | name shown
TABLE = """
claude|claudecode|Claude Code
gemini|googlegemini|Gemini CLI
opencode|opencode|OpenCode
cursor-agent cursor|cursor|Cursor
copilot github-copilot-cli|githubcopilot|GitHub Copilot
qwen qwen-code|qwen|Qwen Code
ollama|ollama|Ollama
llm|huggingface|Hugging Face
windsurf|windsurf|Windsurf
cline|cline|Cline
mistral vibe|mistralai|Mistral
deepseek|deepseek|DeepSeek
replit|replit|Replit
warp|warp|Warp
npm npx|npm|npm
pnpm pnpx|pnpm|pnpm
yarn|yarn|Yarn
bun bunx|bun|Bun
deno|deno|Deno
node nodejs|nodedotjs|Node.js
tsx ts-node tsc|typescript|TypeScript
vite|vite|Vite
next|nextdotjs|Next.js
nuxt nuxi|nuxt|Nuxt
astro|astro|Astro
turbo|turborepo|Turborepo
nx|nx|Nx
webpack|webpack,dv:webpack|webpack
jest|jest|Jest
vitest|vitest|Vitest
playwright|dv:playwright|Playwright
cypress|cypress|Cypress
esbuild|esbuild|esbuild
biome|biome|Biome
eslint|eslint|ESLint
prettier|prettier|Prettier
rollup|rollupdotjs|Rollup
svelte sv|svelte|Svelte
vue|vuedotjs,dv:vuejs|Vue
ng|angular|Angular
storybook|storybook|Storybook
expo|expo|Expo
prisma|prisma|Prisma
drizzle-kit|drizzle|Drizzle
lerna|lerna|Lerna
tailwindcss|tailwindcss|Tailwind CSS
sass|sass,dv:sass|Sass
python python3 py ipython|python|Python
uv uvx|uv|uv
pip pip3 pipx|pypi|pip
poetry|poetry|Poetry
ruff|ruff|Ruff
pytest|pytest|pytest
jupyter jupyter-lab jupyter-notebook|jupyter|Jupyter
conda mamba micromamba|anaconda|Conda
django-admin|django|Django
flask|flask|Flask
fastapi|fastapi|FastAPI
celery|celery|Celery
gunicorn|gunicorn|Gunicorn
black|python|Black
ruby irb|ruby,dv:ruby|Ruby
rails|rubyonrails|Rails
bundle bundler gem|rubygems|RubyGems
php|php,dv:php|PHP
composer|composer|Composer
artisan|laravel|Laravel
symfony|symfony|Symfony
go gofmt|go|Go
cargo rustc rustup rust-analyzer|rust,dv:rust|Rust
java javac jshell jar|openjdk|Java
gradle gradlew|gradle|Gradle
mvn mvnw|apachemaven|Maven
kotlin kotlinc|kotlin|Kotlin
scala scala-cli|scala|Scala
clojure clj lein|clojure|Clojure
swift swiftc|swift|Swift
xcodebuild|xcode|Xcode
dotnet|dotnet|.NET
elixir iex mix|elixir|Elixir
erl rebar3|erlang|Erlang
gleam|gleam|Gleam
ghc ghci cabal stack|haskell|Haskell
ocaml dune opam utop|ocaml|OCaml
julia|julia|Julia
r rscript|r,dv:r|R
lua luajit luarocks|lua|Lua
perl|perl|Perl
nim nimble|nim|Nim
crystal|crystal|Crystal
dart|dart|Dart
flutter|flutter|Flutter
v|v|V
racket raco|racket|Racket
gcc g++ cc|dv:gcc|GCC
clang clang++ clangd lldb|llvm|LLVM
cmake ctest|cmake|CMake
bazel bazelisk|bazel|Bazel
just|just|just
docker|docker|Docker
docker-compose|docker|Docker Compose
podman|podman|Podman
kubectl kubectx kubens|kubernetes|Kubernetes
k9s|kubernetes|K9s
minikube kind k3d|kubernetes|Kubernetes
k3s|k3s|K3s
helm|helm|Helm
terraform|terraform|Terraform
tofu|opentofu|OpenTofu
ansible ansible-playbook|ansible|Ansible
pulumi|pulumi|Pulumi
vagrant|vagrant|Vagrant
packer|packer|Packer
nomad|nomad|Nomad
consul|consul|Consul
vault|vault|Vault
aws|dv:amazonwebservices|AWS
gcloud gsutil|googlecloud|Google Cloud
az|dv:azure|Azure
vercel|vercel|Vercel
netlify|netlify|Netlify
fly flyctl|flydotio|Fly.io
wrangler|cloudflareworkers|Cloudflare Workers
cloudflared|cloudflare|Cloudflare
ngrok|ngrok|ngrok
apt apt-get dpkg|dv:debian|APT
dnf yum rpm|dv:fedora|DNF
supabase|supabase|Supabase
firebase|firebase|Firebase
heroku|dv:heroku|Heroku
railway|railway|Railway
doctl|digitalocean|DigitalOcean
hcloud|hetzner|Hetzner
nginx|nginx|nginx
caddy|caddy|Caddy
traefik|traefikproxy|Traefik
argocd argo|argo|Argo
skaffold|skaffold|Skaffold
jenkins|jenkins,dv:jenkins|Jenkins
circleci|circleci|CircleCI
psql pg_dump postgres pgcli|postgresql|PostgreSQL
mysql mysqldump|mysql|MySQL
mariadb|mariadb|MariaDB
sqlite3 sqlite litecli|sqlite|SQLite
redis-cli redis-server valkey-cli|redis|Redis
mongosh mongo mongod|mongodb|MongoDB
duckdb|duckdb|DuckDB
clickhouse clickhouse-client|clickhouse|ClickHouse
cockroach|cockroachlabs|CockroachDB
neo4j cypher-shell|neo4j|Neo4j
surreal|surrealdb|SurrealDB
turso|turso|Turso
pscale|planetscale|PlanetScale
neonctl|neon|Neon
meilisearch|meilisearch|Meilisearch
elasticsearch|elasticsearch|Elasticsearch
minio mc|minio|MinIO
kafka-topics kafka-console-consumer|apachekafka|Kafka
rabbitmqctl|rabbitmq|RabbitMQ
grafana grafana-server|grafana|Grafana
prometheus promtool|prometheus|Prometheus
vim vi view vimdiff|vim|Vim
nvim neovim|neovim,dv:neovim|Neovim
hx helix|helix|Helix
nano|dv:nano|nano
code code-insiders|dv:vscode|Visual Studio Code
zed zeditor|zedindustries|Zed
subl|sublimetext|Sublime Text
idea|intellijidea|IntelliJ IDEA
git|git|Git
lazygit|git|Lazygit
gh|github|GitHub CLI
glab|gitlab|GitLab CLI
tig gitui|git|Git
jj|git|Jujutsu
git-lfs|git|Git LFS
tmux|tmux|tmux
ffmpeg ffprobe ffplay|ffmpeg|FFmpeg
curl|curl|curl
brew|homebrew|Homebrew
pacman makepkg yay paru|archlinux|pacman
nix nix-shell nix-build nixos-rebuild home-manager|nixos|Nix
starship|starship|Starship
flatpak|flatpak|Flatpak
tailscale|tailscale|Tailscale
wg wg-quick|wireguard|WireGuard
rclone|rclone|Rclone
httpie http|httpie|HTTPie
postman|postman|Postman
k6|k6|k6
mpv|mpv|mpv
yt-dlp youtube-dl|youtube|yt-dlp
blender|blender|Blender
godot|godotengine|Godot
arduino-cli|arduino|Arduino
pio platformio|platformio|PlatformIO
idf.py esptool|espressif|Espressif
mpremote|micropython|MicroPython
typst|typst|Typst
latexmk pdflatex xelatex lualatex|latex|LaTeX
obsidian|obsidian|Obsidian
graphql|graphql|GraphQL
hyprctl hyprland|hyprland|Hyprland
swaymsg|sway|Sway
i3-msg|i3|i3
kde-open kwin|kde|KDE
gnome-shell|gnome|GNOME
wayland-info|wayland|Wayland
colima|docker|Colima
openssl|openssl|OpenSSL
pass gopass|passbolt|pass
op|1password|1Password
bw|bitwarden|Bitwarden
"""

si_root, dv_root = (Path(a) for a in sys.argv[1:3])
si_data = {x["slug"]: x for x in json.loads((si_root / "data/simple-icons.json").read_text())}
dv_data = {x["name"]: x for x in json.loads((dv_root / "devicon.json").read_text())}
TAG = re.compile(r"\{[^}]*\}")


def from_simple_icons(slug):
    meta = si_data.get(slug)
    if meta is None:
        return None, "missing"
    licence = (meta.get("license") or {}).get("type")
    if licence not in SHIPPABLE:
        return None, f"licence {licence}"
    svg = ET.fromstring((si_root / f"icons/{slug}.svg").read_text())
    d = [p.get("d") for p in svg.iter() if TAG.sub("", p.tag) == "path"]
    return {
        "view": svg.get("viewBox"),
        "mark": d,
        "colour": "#" + meta["hex"],
        "from": f"simple-icons {SI_VERSION}: {meta['title']}",
        "licence": licence or "CC0-1.0",
    }, None


def from_devicon(name):
    meta = dv_data.get(name)
    files = [dv_root / f"icons/{name}/{name}-{kind}.svg" for kind in ("plain", "original")]
    file = next((f for f in files if f.exists()), None)
    if meta is None or file is None:
        return None, "missing"
    h = (meta.get("color") or "#000000").lstrip("#")
    svg = ET.fromstring(file.read_text())
    shapes = [e for e in svg.iter() if TAG.sub("", e.tag) not in ("svg", "g", "defs", "title", "style")]
    if any(TAG.sub("", e.tag) != "path" for e in shapes) or any(e.get("transform") for e in svg.iter()):
        return None, "not plain paths"
    return {
        "view": svg.get("viewBox"),
        "mark": [e.get("d") for e in shapes],
        "colour": "#" + "".join(c * (2 if len(h) == 3 else 1) for c in h).upper(),
        "from": f"devicon {DV_VERSION}: {name}",
        "licence": "MIT",
    }, None


rows, skipped = [], []
for line in TABLE.strip().splitlines():
    commands, source, label = line.split("|")
    whys = []
    for one in source.split(","):
        row, why = from_devicon(one[3:]) if one.startswith("dv:") else from_simple_icons(one)
        if row is not None:
            break
        whys.append(f"{one}: {why}")
    if row is None:
        skipped.append(f"{commands.split()[0]} ({', '.join(whys)})")
        continue
    rows.append({"name": commands.split()[0], "commands": commands.split()[1:], "label": label, **row})

out = Path(__file__).resolve().parent.parent / "data/programs/marks.json"
out.write_text(
    "{\"programs\": [\n" + ",\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n]}\n"
)
print(f"{len(rows)} programs, {sum(1 + len(r['commands']) for r in rows)} commands -> {out}")
print("skipped:", "; ".join(skipped) or "none")
