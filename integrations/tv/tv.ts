// The live office as a video for one TV: drawn and encoded here only while it watches.
//   bun tv.ts <address to listen on> <port> <allowed address>...
// Its remote picks agents, with arrows or a pointer: OK opens one's card, OK
// again their terminal on this PC, Back undoes. Left alone, it tours the floors.
// It needs `pixtuoid web` running, scripts/build-web-app.sh built, and ffmpeg
// with NVENC. It shows the office, with session names and an open card's text, to
// the addresses it allows, and nobody else.
import { constants, setPriority } from "node:os";
const [bind, port, ...allowed] = Bun.argv.slice(2);
// A little work, but on time: under a build that fills the CPU the picture
// stopped for seconds, more so as a scheduled task, which starts below normal.
const SOON = constants.priority.PRIORITY_ABOVE_NORMAL;
setPriority(SOON);
const FPS = 30, WIDTH = 1920, HEIGHT = 1080, FRAMINGS = [70, 90, 115, 135];
/** Where `pixtuoid web` answers. */
const OFFICE = process.env.PIXTUOID_URL ?? "http://127.0.0.1:47821";
const dist = `${import.meta.dir}/../../crates/pixtuoid/src/web/dist`;
const { initSync, LiveOffice } = await import(`${dist}/pixtuoid_web.js`);
const { memory } = initSync({ module: await Bun.file(`${dist}/pixtuoid_web_bg.wasm`).arrayBuffer() });
const office = new LiveOffice();
office.set_large_names(true);
/** What ends the stream each screen watches, by address. */
const streams = new Map<string, () => void>();
let zoom = 1, unit = 1, viewers = 0, cost = 0, frames = 0;
let handled = 0;

async function follow() {
  let lost = false;
  for (;;) {
    try {
      const reply = await fetch(`${OFFICE}/events`);
      lost = false;
      let rest = "";
      const text = new TextDecoder();
      for await (const chunk of reply.body!) {
        rest += text.decode(chunk, { stream: true });
        const events = rest.split("\n\n");
        rest = events.pop()!;
        for (const event of events) {
          const rows = event.split("\n"), data = rows.find((row) => row.startsWith("data: "))?.slice(6);
          if (!data) continue;
          if (rows.includes("event: signals")) office.set_signals(data);
          else if (!rows.some((row) => row.startsWith("event: "))) office.apply(data, Date.now());
          office.set_offline(false);
        }
      }
    } catch (error) {
      if (!lost) console.log(`office: ${error}`);
      lost = true;
    }
    office.set_offline(true);
    await Bun.sleep(2000);
  }
}
void follow();

// The tour: the whole company, then every floor with somebody, longer where an
// agent waits for the user.
let leave = 0;
function tour(now: number) {
  if (office.day_shown()) {
    // A day left paused is left.
    if (!paused && !office.day_over()) leave = now + CARD;
    else if (now >= leave) office.stop_day();
    return;
  }
  if (now < leave) return;
  office.let_go();
  const floors: { floor: number; projects: { waiting: number }[] }[] = JSON.parse(office.directory());
  if (floors.length === 0) return;
  const at = floors.findIndex((row) => row.floor === office.floor());
  // From the top floor down, and out to the whole company after the last.
  if (!office.building_shown() && floors.length > 1 && at === floors.length - 1) {
    office.show_building(true);
    leave = now + 20_000;
    return;
  }
  office.show_building(false);
  const next = floors[(at + 1) % floors.length]!;
  if (next.floor !== office.floor()) office.go_to(next.floor, now);
  leave = now + (next.projects.some((p) => p.waiting > 0) ? 30_000 : 14_000);
}

/** How long the office stays where the remote left it before the tour goes on. */
const HELD = 60_000;
/** How long a day takes to play, and its closing card stays. */
const REPLAY = 60_000, CARD = 40_000;
let paused = false;

/** What the last press leads to, for the screen to say. */
let hint = "";

/** The day on its way, and what to say once it is here. */
let gathering: Promise<string> | undefined;
async function playDay(): Promise<string> {
  try {
    const reply = await fetch(`${OFFICE}/day`, { headers: { "X-Pixtuoid": "1" } });
    if (!reply.ok) throw new Error(`the day: ${reply.status}`);
    office.play_day(await reply.text(), Date.now(), REPLAY);
    office.show_building(true);
    paused = false;
    return "\u25c0\u25b6: jump \u00b7 OK: pause \u00b7 \u25b2: the office \u00b7 Back: stop";
  } catch (error) {
    console.log(String(error));
    return "The day could not be read";
  } finally {
    gathering = undefined;
  }
}

/** A key while a day plays. */
function pressDay(key: string): boolean {
  const now = Date.now();
  if (key === "ArrowLeft" || key === "ArrowRight") office.seek_day(key === "ArrowLeft" ? -0.05 : 0.05, now);
  else if (key === "ArrowUp" || key === "ArrowDown") office.show_building(!office.building_shown());
  else if (key === "Enter") {
    if (office.day_over()) return true;
    paused = !paused;
    office.pause_day(paused, now);
  } else if (key === "Back") {
    office.stop_day();
    office.show_building(true);
  } else return false;
  return true;
}

/** A key over the whole company. */
function pressBuilding(key: string): boolean {
  if (key === "ArrowUp" || key === "ArrowDown") office.steer_building(key === "ArrowUp");
  else if (key === "Enter") office.enter_building(Date.now());
  else if (key === "ArrowRight") {
    hint = "Gathering the last day\u2026";
    gathering ??= playDay();
  } else return false;
  return true;
}
const ARROWS: Record<string, [number, number]> = { ArrowUp: [0, -1], ArrowDown: [0, 1], ArrowLeft: [-1, 0], ArrowRight: [1, 0] };

function ride(by: number) {
  const floor = office.floor() + by;
  if (by && floor >= 0 && floor < office.floors()) office.go_to(floor, Date.now());
}

/** Whether the key did something: an unused Back is the browser's. */
function press(key: string): boolean {
  leave = Date.now() + HELD;
  hint = "";
  if (office.day_shown()) return pressDay(key);
  if (office.building_shown()) return pressBuilding(key);
  const way = ARROWS[key];
  if (way) {
    if (!office.steer(...way)) ride(-way[1]);
    return true;
  }
  if (key === "Enter") {
    if (!office.picked()) office.steer(0, 0);
    else if (office.card_open()) void openOnPc();
    else office.open_card(true);
    return true;
  }
  if (key === "Back") {
    if (office.card_open()) office.open_card(false);
    else if (office.picked()) office.let_go();
    else {
      office.show_building(true);
      hint = "\u25b2\u25bc: floor \u00b7 OK: go in \u00b7 \u25b6: replay the day \u00b7 Back: leave";
    }
    return true;
  }
  const near = zoom + ({ PageUp: -1, PageDown: 1 }[key] ?? 0);
  if (FRAMINGS[near] && near !== zoom) { zoom = near; for (const stop of [...streams.values()]) stop(); }
  return false;
}

/** The pointer at `(x, y)` of the video. */
function point(x: number, y: number, click: boolean) {
  if (office.day_shown()) return;
  if (office.building_shown()) {
    // The whole company is drawn a pixel for each of the office's.
    const px = unit / office.scale();
    const floor = office.building_at(Math.floor(x / px), Math.floor(y / px), true);
    if (floor !== undefined) leave = Date.now() + HELD;
    if (click && floor !== undefined) office.enter_building(Date.now());
    return;
  }
  const at = [Math.floor(x / unit), Math.floor(y / unit)] as const;
  if (!click) {
    // An open card stays on its agent under a passing pointer.
    if (!office.card_open() && office.pick_at(...at)) leave = Date.now() + HELD;
    return;
  }
  leave = Date.now() + HELD;
  if (office.card_open() && office.card_at(...at)) return void openOnPc();
  const before = office.card_open() ? office.picked() : undefined;
  if (office.pick_at(...at)) {
    if (before && office.picked() === before) void openOnPc();
    else office.open_card(true);
    return;
  }
  const lift = office.lift_at(...at);
  if (lift) ride(lift);
  else if (office.card_open()) office.open_card(false);
  else office.let_go();
}

async function openOnPc() {
  const agent = office.picked();
  const say = (note: string) => { if (office.picked() === agent) office.say(note, Date.now() + 5000); };
  say("Opening on the PC\u2026");
  const reply = await fetch(`${OFFICE}/focus/${agent}`, { method: "POST", headers: { "X-Pixtuoid": "1" } }).catch(() => null);
  say(reply?.status === 204 ? "Opened on the PC" : reply?.status === 404 ? "No terminal for this agent" : "The office is not answering");
}

function video(screen: string, signal: AbortSignal) {
  // A reloaded page asks anew before its old request is seen to end.
  streams.get(screen)?.();
  const [w = 0, h = 0, side = 1] = office.fit(WIDTH, HEIGHT, FRAMINGS[zoom]!);
  unit = side;
  const scale = office.scale(), size = `${w * scale}x${h * scale}`;
  console.log(`watching: ${w}x${h} units, drawn at ${size}, ${unit} TV pixels a unit`);
  const ffmpeg = Bun.spawn(["ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", size, "-r", String(FPS), "-i", "-",
    "-vf", `scale=${w * unit}:${h * unit}:flags=neighbor,crop=${WIDTH}:${HEIGHT}:0:0,format=yuv420p`,
    "-c:v", "h264_nvenc", "-preset", "p4", "-tune", "ll", "-profile:v", "high", "-level", "4.1", "-rc", "vbr", "-cq", "21", "-b:v", "0", "-maxrate", "12M", "-bufsize", "12M", "-g", String(FPS * 2), "-bf", "0",
    "-f", "mp4", "-movflags", "empty_moov+default_base_moof+frag_keyframe", "-frag_duration", "33000", "-flush_packets", "1", "-"],
    { stdin: "pipe", stdout: "pipe", stderr: "inherit", windowsHide: true });
  setPriority(ffmpeg.pid, SOON);
  viewers++;
  let live = true;
  const began = performance.now();
  let sent = 0;
  // A screen that leaves ends ffmpeg under a frame on its way there.
  const send = async (frame: Uint8Array, times: number) => {
    try {
      await Promise.all([...Array.from({ length: times }, () => ffmpeg.stdin.write(frame)), ffmpeg.stdin.flush()]);
    } catch {
      stop();
    }
  };
  const timer = setInterval(() => {
    const owed = Math.floor((performance.now() - began) / (1000 / FPS)) - sent;
    if (owed <= 0) return;
    const start = performance.now(), now = Date.now();
    tour(now);
    office.step(now, w, h);
    const frame = new Uint8Array(memory.buffer, office.frame_ptr(), office.frame_len());
    void send(frame.slice(), Math.min(owed, 3));
    sent += owed;
    cost += performance.now() - start;
    frames++;
  }, 8);
  const stop = () => {
    if (!live) return;
    live = false;
    viewers--;
    clearInterval(timer);
    if (streams.get(screen) === stop) streams.delete(screen);
    ffmpeg.kill();
    console.log("stopped watching");
  };
  streams.set(screen, stop);
  signal.addEventListener("abort", stop);
  void ffmpeg.exited.then(stop);
  return new Response(ffmpeg.stdout, { headers: { "content-type": "video/mp4", "cache-control": "no-store" } });
}

const page = `<!doctype html><html lang="it"><meta charset="utf-8"><title>Ufficio</title>
<style>html,body{margin:0;height:100%;background:#000;overflow:hidden}video{width:100vw;height:100vh;object-fit:contain;display:block}
#tip{position:fixed;left:50%;bottom:6vh;transform:translateX(-50%);padding:1.6vh 2.4vw;border-radius:1.4vh;background:#000b;color:#fff;font:600 3.4vh system-ui,sans-serif;transition:opacity .6s}</style>
<video id="v" muted autoplay playsinline></video><div id="tip"></div>
<script>
const v = document.getElementById("v"), tip = document.getElementById("tip"), errors = [], above = [...location.ancestorOrigins ?? []],
  // Only the app frames it: a site that did would press its keys.
  app = location.search === "?app" && above.length === 1 && !/^https?:/.test(above[0]);
tip.textContent = app ? "Arrows: pick an agent \\u00b7 OK: open their card \\u00b7 Back: the whole company" : "Press OK, then point at an agent";
addEventListener("error", (e) => errors.push(String(e.message)));
setTimeout(() => (tip.style.opacity = 0), 12000);
const full = () => { tip.style.opacity = 0; if (!app && !document.fullscreenElement) document.documentElement.requestFullscreen().catch((e) => errors.push(String(e))); void v.play(); };
const post = (path, body) => fetch(path, { method: "POST", body });
let hush;
// Whether the press did something.
const press = async (name) => {
  const { used, say, more } = await (await post("/key", name)).json();
  if (more) void press("more").catch(() => {});
  if (say) { tip.textContent = say; tip.style.opacity = 1; clearTimeout(hush); hush = setTimeout(() => (tip.style.opacity = 0), 8000); }
  return used;
};
// Where on the video, which keeps its shape in the window, a pointer is.
const point = (e, click) => {
  const s = Math.min(innerWidth / 1920, innerHeight / 1080), x = (e.clientX - (innerWidth - 1920 * s) / 2) / s, y = (e.clientY - (innerHeight - 1080 * s) / 2) / s;
  if (x >= 0 && y >= 0 && x < 1920 && y < 1080) void post("/point", JSON.stringify({ x, y, click })).catch(() => {});
};
let moved = 0, key;
addEventListener("pointermove", (e) => { if (performance.now() - moved > 80) { moved = performance.now(); key = "move " + e.clientX + "," + e.clientY; point(e, false); } });
addEventListener("click", (e) => { key = "click " + e.clientX + "," + e.clientY; full(); point(e, true); });
// The TV's own Back goes back a page: one of these is there to be gone back
// from, and comes again while Back has something to undo here.
if (!app) history.pushState(1, "");
const back = async () => { const used = await press("Back"); if (used) history.pushState(1, ""); else history.back(); };
addEventListener("popstate", () => { key = "back"; void back(); });
// In the app, a Back with nothing to undo closes it.
const undo = async () => { if (!(await press("Back")) && app) parent.postMessage("leave", "*"); };
// By code: a TV names its keys by it alone.
const NAMES = { 13: "Enter", 37: "ArrowLeft", 38: "ArrowUp", 39: "ArrowRight", 40: "ArrowDown", 33: "PageUp", 34: "PageDown", 27: "Back", 10009: "Back" };
const pressed = (e) => {
  key = e.key + "/" + e.keyCode;
  const name = NAMES[e.keyCode];
  if (!name) return false;
  if (name === "Back") void undo();
  else { full(); void press(name).catch(() => {}); }
  return true;
};
addEventListener("keydown", (e) => { if (pressed(e)) e.preventDefault(); });
addEventListener("message", (e) => { if (app && e.source === parent) pressed(e.data); });
// How far behind the live end it plays, in seconds: closer until it stalls.
let target = 0.2, stalls = 0;
v.addEventListener("waiting", () => { if (v.currentTime > 1) { stalls++; target = Math.min(0.8, target + 0.1); } });
async function play() {
  const media = new MediaSource();
  v.src = URL.createObjectURL(media);
  await new Promise((r) => media.addEventListener("sourceopen", r, { once: true }));
  const buffer = media.addSourceBuffer('video/mp4; codecs="avc1.640029"');
  const settled = () => new Promise((r, no) => { buffer.addEventListener("updateend", r, { once: true }); buffer.addEventListener("error", no, { once: true }); });
  const reader = (await fetch("/video", { headers: { "X-Pixtuoid": "1" } })).body.getReader();
  void v.play();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    const wait = settled(); buffer.appendBuffer(value); await wait;
    if (!buffer.buffered.length) continue;
    const end = buffer.buffered.end(buffer.buffered.length - 1), start = buffer.buffered.start(0);
    const behind = end - v.currentTime;
    if (behind > 2) v.currentTime = end - target;
    else if (behind > target + 0.15) v.playbackRate = 1.1;
    else if (behind <= target) v.playbackRate = 1;
    if (v.currentTime - start > 20) { const w = settled(); buffer.remove(start, v.currentTime - 8); await w; }
  }
}
(async () => { for (;;) { try { await play(); } catch (e) { errors.push(String(e)); } await new Promise((r) => setTimeout(r, 1000)); } })();
let last = { t: performance.now(), n: 0, d: 0 };
setInterval(() => {
  const q = v.getVideoPlaybackQuality(), t = performance.now(), b = v.buffered;
  fetch("/report", { method: "POST", body: JSON.stringify({ page: [innerWidth, innerHeight], in: above, full: !!document.fullscreenElement, video: [v.videoWidth, v.videoHeight], fps: +((q.totalVideoFrames - last.n) / (t - last.t) * 1000).toFixed(1), dropped: q.droppedVideoFrames - last.d, behind: b.length ? +(b.end(b.length - 1) - v.currentTime).toFixed(2) : null, paused: v.paused, stalls, target: +target.toFixed(1), rate: v.playbackRate, key, errors: errors.splice(0) }) }).catch(() => {});
  last = { t, n: q.totalVideoFrames, d: q.droppedVideoFrames };
}, 5000);
let version;
setInterval(async () => { try { const now = await (await fetch("/version")).text(); if (version && now !== version) return setTimeout(() => location.reload(), 4000); version = now; } catch {} }, 3000);
</script></html>`;
const version = String(Date.now());

const server = Bun.serve({
  hostname: bind, port: Number(port), idleTimeout: 0, maxRequestBodySize: 16_384,
  async fetch(request, server) {
    const screen = server.requestIP(request)?.address ?? "";
    // A name of another site's pointed here is not this one.
    if (!allowed.includes(screen) || request.headers.get("host") !== server.url.host) return new Response(null, { status: 403 });
    const { pathname } = new URL(request.url), post = request.method === "POST";
    // Another site open on an allowed machine may not press for it.
    if (post && request.headers.get("origin") !== server.url.origin) return new Response(null, { status: 403 });
    if (post && pathname === "/report") {
      console.log(`${new Date().toLocaleTimeString("it")} ${(await request.text()).slice(0, 2000).replace(/\p{Cc}/gu, "")} | PC ${frames ? (cost / frames).toFixed(1) : "-"} ms a frame, ${((cost / Math.max(1, performance.now() - handled)) * 100).toFixed(0)}% of a core, ${viewers} watching, floor ${office.floor() + 1}/${office.floors()}`);
      cost = frames = 0; handled = performance.now();
      return new Response(null, { status: 204 });
    }
    if (post && pathname === "/key") {
      const key = await request.text();
      if (key === "more") return Response.json({ used: true, say: await gathering });
      const used = press(key);
      return Response.json({ used, say: hint, more: gathering !== undefined });
    }
    if (post && pathname === "/point") {
      const { x, y, click } = await request.json() as { x: number; y: number; click: boolean };
      if (!(x >= 0 && x < WIDTH && y >= 0 && y < HEIGHT)) return new Response(null, { status: 400 });
      point(x, y, click === true);
      return new Response(null, { status: 204 });
    }
    if (request.method !== "GET") return new Response(null, { status: 405 });
    if (pathname === "/") return new Response(page, { headers: { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" } });
    // The app's shell asks from its own origin.
    if (pathname === "/version") return new Response(version, { headers: { "access-control-allow-origin": "*" } });
    // Another site can neither read the picture nor end the stream a screen watches.
    if (pathname === "/video" && !request.headers.has("x-pixtuoid")) return new Response(null, { status: 403 });
    if (pathname === "/video") return video(screen, request.signal);
    return new Response(null, { status: 404 });
  },
});
console.log(`open at ${server.url}`);
