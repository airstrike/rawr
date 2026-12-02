"""Save-path probe (D1152.7 step 1): time program-only saves to a running
iced program through `rawr mcp`.

Usage: probe.py PROJECT OUT [SAVES]

PROJECT is a work directory for the program. It gets this bench's
Cargo.toml when it has none, so a directory that already holds a built
runner of the same dependencies keeps it, and its src/main.rs is always
this bench's base. OUT gets mcp.log, one PNG per step and report.json.
SAVES (4) is how many saves to make; each is the next of EDITS, made over
the last, and every one changes the program's own code alone: a padding
or a text the base already uses, so no save needs new crate code.

Environment: RAWR_HOME (required, as for rawr's other benches), RAWR (the
rawr binary; the worktree's target/local/rawr by default), DEBUG_RUNTIME=1
for the opt-0 runtime instead of the default opt-3 one, SAMPLE=SECONDS to
`sample` the owner and the runner for that long from each save, into OUT.

Each save reports, from the moment the file is written:
- each stderr line of the owner and the runner, at the time `wait` returned
  it, so the phase lines time the phases;
- `admitted`, the runner's line that the generation is admitted;
- `event`, the session's swapped, failed or restarting event;
- `pixels`, after one click on the button through rawr's input once the
  event came: the time the screenshot after that click returned. iced
  builds its view again only after a message (D1152.6), so the click is
  what shows the edit until iced's reload hook lands.
- `changed`, whether the edited region drew anew: the window below the
  button, which every edit changes and the click's new count never does.
All times are seconds, unverified until the root takes them on a quiet
machine with a release build.
"""
import base64, hashlib, json, os, re, shutil, struct, subprocess, sys, time, zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
EDITS = [
    (".padding(20)", ".padding(30)"),
    ('text("framed")', 'text("framed again")'),
    (".padding(30)", ".padding(20)"),
    ('text("framed again")', 'text("framed")'),
]
# The button is the column's first widget, so no edit moves it. Every
# edit is below it, from EDITED down, in the window's points.
BUTTON = (14, 44)
EDITED = 64

project, out = sys.argv[1], sys.argv[2]
saves = int(sys.argv[3]) if len(sys.argv) > 3 else len(EDITS)
os.makedirs(out, exist_ok=True)
os.makedirs(project + "/src", exist_ok=True)
if not os.path.exists(project + "/Cargo.toml"):
    shutil.copy(HERE + "/Cargo.toml", project + "/Cargo.toml")
main = project + "/src/main.rs"
with open(HERE + "/src/main.rs") as file:
    text = file.read()
with open(main, "w") as file:
    file.write(text)

env = dict(os.environ)
for name in ("CARGO_TARGET_DIR", "RUSTFLAGS", "RAWR_CRATE_SOURCE", "RAWR_RUNTIME_OPT_LEVEL"):
    env.pop(name, None)
env.update(RAWR_VERBOSE="1")
if os.environ.get("DEBUG_RUNTIME"):
    env["RAWR_RUNTIME_OPT_LEVEL"] = "0"
rawr = os.environ.get("RAWR", ROOT + "/target/local/rawr")
log = open(out + "/mcp.log", "w")
server = subprocess.Popen([rawr, "mcp", project], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=log, env=env, text=True)
began = time.time()
ident = [0]


def request(method, params):
    ident[0] += 1
    server.stdin.write(json.dumps({"jsonrpc": "2.0", "id": ident[0], "method": method,
                                   "params": params}) + "\n")
    server.stdin.flush()
    for line in server.stdout:
        message = json.loads(line)
        if message.get("id") == ident[0]:
            return message
    raise SystemExit("server ended")


def call(tool, **arguments):
    started = time.time()
    reply = request("tools/call", {"name": tool, "arguments": arguments})
    texts = [item["text"] for item in reply.get("result", {}).get("content", [])
             if item.get("type") == "text"]
    text = "\n".join(texts)
    log.write(f"--- {tool} {arguments} ({time.time() - started:.3f}s) "
              f"[t={time.time() - began:.3f}]\n{text}\n")
    log.flush()
    return reply, text


def region(data, top):
    """The digest of an 8-bit, non-interlaced PNG's rows from `top` down,
    each still filtered: a filtered row is its encoder's function of its
    pixels and the row above's, so two screenshots by the same encoder
    give the same digest exactly when the region and the row above it
    are the same."""
    width, height, depth, kind = struct.unpack(">IIBB", data[16:26])
    if depth != 8:
        raise SystemExit(f"a screenshot of depth {depth}")
    stride = width * {0: 1, 2: 3, 4: 2, 6: 4}[kind] + 1
    packed, at = b"", 8
    for _ in range(len(data)):
        if at >= len(data):
            break
        length, chunk = struct.unpack(">I4s", data[at:at + 8])
        if chunk == b"IDAT":
            packed += data[at + 8:at + 8 + length]
        at += 12 + length
    return hashlib.sha256(zlib.decompress(packed)[min(top, height) * stride:]).hexdigest()


def shot(name):
    """The digest of the screenshot's edited region, below the button."""
    reply, text = call("screenshot")
    points = re.search(r"([\d.]+) × ([\d.]+) points", text)
    for item in reply.get("result", {}).get("content", []):
        if item.get("type") == "image":
            data = base64.b64decode(item["data"])
            with open(f"{out}/{name}.png", "wb") as file:
                file.write(data)
            width = struct.unpack(">I", data[16:20])[0]
            scale = width / float(points.group(1)) if points else 1.0
            return region(data, int(EDITED * scale))
    return None


def profile(number):
    """Start `sample` on the owner (rawr-import) and each process it
    started, for SAMPLE seconds."""
    rows = subprocess.run(["ps", "-A", "-o", "pid=,ppid=,comm="], capture_output=True,
                          text=True).stdout.splitlines()
    children = {}
    for row in rows:
        pid, ppid, _ = row.split(None, 2)
        children.setdefault(int(ppid), []).append(int(pid))
    for owner in children.get(server.pid, []):
        for role, pid in [("owner", owner)] + [("runner", kid) for kid in children.get(owner, [])]:
            subprocess.Popen(["sample", str(pid), os.environ["SAMPLE"], "1", "-file",
                              f"{out}/sample-{number}-{role}-{pid}.txt"],
                             stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


def settle(saved):
    """Each line and event after the save, by its time from the save,
    until the save swapped, failed or restarted: at most ten minutes."""
    lines, admitted, event = [], None, None
    while event is None and time.time() - saved < 600:
        _, text = call("wait")
        now = time.time() - saved
        for line in text.splitlines():
            if line.startswith(("rawr", "warning", "error")):
                lines.append((round(now, 3), line))
                if admitted is None and "is admitted" in line:
                    admitted = round(now, 3)
            found = re.match(r"^#\d+ (\w+)", line)
            if found and found.group(1) in ("swapped", "failed", "restarting", "ended"):
                event = (found.group(1), round(now, 3))
    return lines, admitted, event


request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {},
                       "clientInfo": {"name": "savepath", "version": "1"}})
server.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n")
server.stdin.flush()
_, started = call("start", path=project)
print(f"start {time.time() - began:.1f}s: {started.splitlines()[0] if started else ''}", flush=True)
time.sleep(3)
before = shot("base")
report = []
for number in range(saves):
    old, new = EDITS[number % len(EDITS)]
    if old not in text:
        raise SystemExit(f"save {number}: the program has no {old!r}")
    text = text.replace(old, new, 1)
    time.sleep(2)
    with open(main, "w") as file:
        file.write(text)
    saved = time.time()
    if os.environ.get("SAMPLE"):
        profile(number)
    log.write(f"=== save {number}: {old} -> {new} [t={saved - began:.3f}]\n")
    log.flush()
    lines, admitted, event = settle(saved)
    clicked = time.time()
    call("click", x=BUTTON[0], y=BUTTON[1])
    call("move", x=300, y=300)
    after = shot(f"save-{number}")
    pixels = round(time.time() - saved, 3)
    report.append({"save": number, "edit": [old, new], "admitted": admitted,
                   "event": event, "clicked": round(clicked - saved, 3),
                   "pixels": pixels, "changed": after != before, "lines": lines})
    before = after
    print(f"save {number} {new}: admitted {admitted} s, event {event}, pixels {pixels} s",
          flush=True)
    for at, line in lines:
        print(f"  {at:7.3f}  {line}", flush=True)
with open(out + "/report.json", "w") as file:
    json.dump(report, file, indent=1)
call("stop")
server.terminate()
server.wait()
