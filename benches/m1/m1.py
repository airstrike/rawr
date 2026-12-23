"""The M1 saves and the rowcontrol save through `rawr mcp`, recovered from the
copy that gave #2722's numbers, without its memory probes.
Usage: m1.py RAWR_BIN OUT_DIR m1|row [PROJECT] [prepare]
prepare only launches the base and stops, so the edits stay ones rawr has
never seen in that project."""
import base64, json, os, re, shutil, subprocess, sys, threading, time
R = "target/tmp"
BIN, OUT, WHICH = sys.argv[1:4]
M = R + "/m1"
# name, source, where the view on screen before the save draws its counter
if WHICH == "m1":
    P, BASE, FIRST = M + "/tinted", M + "/m1-base.rs", 70.0
    SAVES = [("edit1", M + "/m1-edit1.rs", 70.0, 132.0), ("edit2", M + "/m1-edit2.rs", 132.0, 172.0),
             ("row", M + "/row-edit1.rs", 172.0, 102.0), ("nest", M + "/nest-edit1.rs", 102.0, 174.0)]
elif WHICH in ("scroll", "combo"):
    P, BASE, FIRST = M + "/tinted", M + "/m1-base.rs", 70.0
    SAVES = [(WHICH, M + f"/{WHICH}-edit1.rs", 70.0, 70.0)]
else:
    P, BASE, FIRST = R + "/rowcontrol", R + "/rowcontrol/src/main.rs.step1", None
    SAVES = [("button", R + "/rowcontrol/src/main.rs.step2", None, None)]
if len(sys.argv) > 4: P = sys.argv[4]
PREPARE = len(sys.argv) > 5 and sys.argv[5] == "prepare"
# relaunch: launch and stop once first, so the measured save follows a relaunch.
RELAUNCH = len(sys.argv) > 5 and sys.argv[5] == "relaunch"
os.makedirs(OUT, exist_ok=True)
env = dict(os.environ)
for name in ("CARGO_TARGET_DIR", "RUSTFLAGS", "RAWR_CRATE_SOURCE", "RAWR_RUNTIME_OPT_LEVEL", "CARGO_BUILD_JOBS"):
    env.pop(name, None)
env.update(RUST_BACKTRACE="1", RAWR_HOME=R + "/rawr-home", RAWR_VERBOSE="1")
log = open(OUT + "/mcp.log", "w")
server = subprocess.Popen([BIN, "mcp", P], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=log, env=env, text=True)
ids = iter(range(1, 10**6))
def request(method, params):
    ident = next(ids)
    server.stdin.write(json.dumps({"jsonrpc": "2.0", "id": ident, "method": method, "params": params}) + "\n")
    server.stdin.flush()
    for line in server.stdout:
        message = json.loads(line)
        if message.get("id") == ident:
            return message
    raise SystemExit("server ended")
def call(tool, **arguments):
    limit = 3600 if tool == "start" else 900 if tool == "wait" else 300
    def expire():
        print(f"timeout: {tool}", flush=True); server.terminate(); os._exit(2)
    timer = threading.Timer(limit, expire); timer.daemon = True; timer.start()
    began = time.time()
    try:
        reply = request("tools/call", {"name": tool, "arguments": arguments})
    finally:
        timer.cancel()
    text = "\n".join(i["text"] for i in reply.get("result", {}).get("content", []) if i.get("type") == "text") or json.dumps(reply)[:2000]
    log.write(f"--- {tool} {arguments} ({time.time() - began:.1f}s)\n{text}\n"); log.flush()
    return reply, text
def shot(name):
    for item in call("screenshot")[0].get("result", {}).get("content", []):
        if item.get("type") == "image":
            kind = item.get("mimeType", "image/png").split("/")[-1]
            open(f"{OUT}/{name}.{kind}", "wb").write(base64.b64decode(item["data"])); return
    print("no shot", name, flush=True)
def settle(name, began):
    # A swap counts only when the text since the last swap shows the runner
    # compiling a source: a launch's own late reload ("a save parsed 0 sources")
    # can still sit in the queue when the save is written, and `wait` returns it at once.
    seen, pending = "", ""
    while time.time() - began < 900:
        text = call("wait")[1]; seen += text
        # The runner's stderr arrives in pieces that may split a line, each
        # after its own `wait` header: only the pieces, joined, are read.
        pending += text.split("--- stderr ---\n", 1)[1] if "--- stderr ---\n" in text else ""
        events = re.findall(r"^#\d+ (\w+)", text, re.M)
        if "swapped" in events:
            parsed = [int(n) for n in re.findall(r"^rawr runner: a save parsed (\d+) sources", pending, re.M)]
            if not any(parsed):
                print(name, "ignored a swap that compiled no source", f"{time.time() - began:.2f}s", flush=True)
                pending = ""; continue
        for event in ("swapped", "failed", "ended", "exited"):
            if event in events:
                print(name, event, f"{time.time() - began:.2f}s", flush=True); return event
        if "restarting" in seen and "running" in events:
            print(name, "restarted", f"{time.time() - began:.2f}s", flush=True); return "restarted"
    print(name, "no event", flush=True); return "none"
request("initialize", {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "m1", "version": "1"}})
server.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/initialized"}) + "\n"); server.stdin.flush()
shutil.copy(BASE, P + "/src/main.rs")
if RELAUNCH:
    began = time.time(); call("start", path=P)
    print(f"first launch {time.time() - began:.1f}s", flush=True); call("stop")
began = time.time(); text = call("start", path=P)[1]
print(f"launch {time.time() - began:.1f}s", text[:200].replace("\n", " "), flush=True)
time.sleep(3); shot("base")
if PREPARE:
    call("stop"); server.terminate(); print("prepared", flush=True); sys.exit(0)
if FIRST:
    call("click", x=12, y=FIRST); call("move", x=600, y=500); shot("base-clicked")
for name, source, before, after in SAVES:
    log.write(f"=== saved {name}\n"); log.flush()
    shutil.copy(source, P + "/src/main.rs"); event = settle(name, time.time())
    time.sleep(2); shot(name)
    if before:
        clicked = call("click", x=12, y=before if event == "swapped" else after)[1]
        # What the program said last, where the click ended it.
        if "isn't running" in clicked:
            print("ended at the click:", call("wait")[1][-3000:], flush=True)
        call("move", x=600, y=500)
        shot(name + "-clicked")
    else:
        # The row's button sits under the wrapped container; found on the warm-up's screenshot.
        for _ in range(2): call("click", x=float(os.environ.get("ROW_X", "20")), y=float(os.environ.get("ROW_Y", "192")))
        shot(name + "-clicked")
if WHICH == "row":
    def late(): print("no output after the clicks", flush=True); call("stop"); os._exit(0)
    t = threading.Timer(20, late); t.daemon = True; t.start()
    print("after the clicks:", call("wait")[1][-400:], flush=True); t.cancel()
call("stop"); server.terminate(); shutil.copy(BASE, P + "/src/main.rs"); print("finished", flush=True)
