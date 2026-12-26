// The live office as a video for one TV: drawn and encoded here only while it watches.
//   bun tv.ts <address to listen on> <port> <allowed address>...
// It needs `pixtuoid web` running, scripts/build-web-app.sh built, and ffmpeg
// with NVENC. It shows session names to the addresses it allows, and nobody else.
const [bind, port, ...allowed] = Bun.argv.slice(2);
const FPS = 30, WIDTH = 1920, HEIGHT = 1080, FRAMINGS = [70, 90, 115, 135];
const dist = `${import.meta.dir}/../../crates/pixtuoid/src/web/dist`;
const { initSync, LiveOffice } = await import(`${dist}/pixtuoid_web.js`);
const { memory } = initSync({ module: await Bun.file(`${dist}/pixtuoid_web_bg.wasm`).arrayBuffer() });
const office = new LiveOffice();
// Who stood where at each moment of the stream on air, in TV pixels.
type Moment = { t: number; people: object[] };
let moments: Moment[] = [];
let zoom = 1, viewers = 0, cost = 0, frames = 0;
let handled = 0;

async function follow() {
  for (;;) {
    try {
      const reply = await fetch("http://127.0.0.1:47821/events");
      let rest = "";
      const text = new TextDecoder();
      for await (const chunk of reply.body!) {
        rest += text.decode(chunk, { stream: true });
        const lines = rest.split("\n");
        rest = lines.pop()!;
        for (const line of lines) if (line.startsWith("data: ")) {
          office.apply(line.slice(6), Date.now());
          office.set_offline(false);
        }
      }
    } catch (error) { console.log(`office: ${error}`); }
    office.set_offline(true);
    await Bun.sleep(2000);
  }
}
void follow();

// The tour: every floor with somebody, longer where an agent waits for the user.
let leave = 0;
function tour(now: number) {
  if (now < leave) return;
  const floors: { floor: number; projects: { waiting: number }[] }[] = JSON.parse(office.directory());
  if (floors.length === 0) return;
  const at = floors.findIndex((row) => row.floor === office.floor());
  const next = floors[(at + floors.length - 1) % floors.length]!;
  if (next.floor !== office.floor()) office.go_to(next.floor, now);
  leave = now + (next.projects.some((p) => p.waiting > 0) ? 30_000 : 14_000);
}

function press(key: string) {
  const step = { ArrowUp: 1, ArrowDown: -1 }[key];
  const floor = office.floor() + (step ?? 0);
  if (step && floor >= 0 && floor < office.floors()) office.go_to(floor, Date.now());
  const near = zoom + ({ ArrowRight: -1, ArrowLeft: 1 }[key] ?? 0);
  if (FRAMINGS[near] && near !== zoom) { zoom = near; for (const stop of [...streams]) stop(); }
  leave = Date.now() + 60_000;
}

const streams = new Set<() => void>();
function video(signal: AbortSignal) {
  const [w = 0, h = 0, unit = 0] = office.fit(WIDTH, HEIGHT, FRAMINGS[zoom]!);
  const scale = office.scale(), size = `${w * scale}x${h * scale}`;
  console.log(`watching: ${w}x${h} units, drawn at ${size}, ${unit} TV pixels a unit`);
  const ffmpeg = Bun.spawn(["ffmpeg", "-hide_banner", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgba", "-s", size, "-r", String(FPS), "-i", "-",
    "-vf", `scale=${w * unit}:${h * unit}:flags=neighbor,crop=${WIDTH}:${HEIGHT}:0:0,format=yuv420p`,
    "-c:v", "h264_nvenc", "-preset", "p4", "-tune", "ll", "-profile:v", "high", "-level", "4.1", "-rc", "vbr", "-cq", "21", "-b:v", "0", "-maxrate", "12M", "-bufsize", "12M", "-g", String(FPS * 2), "-bf", "0",
    "-f", "mp4", "-movflags", "empty_moov+default_base_moof+frag_keyframe", "-frag_duration", "100000", "-flush_packets", "1", "-"],
    { stdin: "pipe", stdout: "pipe", stderr: "inherit", windowsHide: true });
  viewers++;
  moments = [];
  let live = true, sampled = -1;
  const began = performance.now();
  let sent = 0;
  const timer = setInterval(() => {
    const owed = Math.floor((performance.now() - began) / (1000 / FPS)) - sent;
    if (owed <= 0) return;
    const start = performance.now(), now = Date.now();
    tour(now);
    office.step(now, w, h);
    const frame = new Uint8Array(memory.buffer, office.frame_ptr(), office.frame_len());
    for (let i = 0; i < Math.min(owed, 3); i++) ffmpeg.stdin.write(frame.slice());
    void ffmpeg.stdin.flush();
    if (sent - sampled >= 3 || sampled < 0) {
      sampled = sent;
      const colors = new Map<string, string>(JSON.parse(office.directory()).flatMap((row: { projects: { name: string; color?: string }[] }) => row.projects.map((p) => [p.name, p.color ?? ""])));
      const people = (JSON.parse(office.people(now)) as { project: string; x: number; y: number; w: number; h: number }[])
        .map(({ x, y, w, h, ...who }) => ({ ...who, color: colors.get(who.project), x: (x + w / 2) * unit, y: (y + h / 2) * unit, w: w * unit }));
      moments.push({ t: sent / FPS, people });
      if (moments.length > 200) moments.shift();
    }
    sent += owed;
    cost += performance.now() - start;
    frames++;
  }, 8);
  const stop = () => {
    if (!live) return;
    live = false;
    viewers--;
    clearInterval(timer);
    streams.delete(stop);
    ffmpeg.kill();
    console.log("stopped watching");
  };
  streams.add(stop);
  signal.addEventListener("abort", stop);
  void ffmpeg.exited.then(stop);
  return new Response(ffmpeg.stdout, { headers: { "content-type": "video/mp4", "cache-control": "no-store" } });
}

const page = `<!doctype html><html lang="it"><meta charset="utf-8"><title>Ufficio</title>
<style>html,body{margin:0;height:100%;background:#000;overflow:hidden}video{width:100vw;height:100vh;object-fit:contain;display:block}
#stage{position:fixed;left:50%;top:50%;width:1920px;height:1080px;overflow:hidden}#stage video{width:1920px;height:1080px}
.who{position:absolute;left:0;top:0;height:52px;margin:-26px 0 0;padding:0 14px;border-radius:12px;box-sizing:border-box;display:flex;align-items:center;justify-content:center;white-space:nowrap;font:700 38px/1 "Samsung One",system-ui,sans-serif;color:#fff;background:#10141c;border:3px solid #5a6272;transition:transform .1s linear;will-change:transform}
.who.idle{color:#aab2c0}.who.running{border-color:#4ade80;color:#d9ffe5}.who.lead{color:#fff;font-weight:800}
.who.waiting{background:#ffc93c;color:#1a1300;border-color:#fff3c4;z-index:2;animation:call 1.1s ease-in-out infinite}
@keyframes call{50%{background:#ff9f1c}}
#tip{z-index:3;position:fixed;left:50%;bottom:6vh;transform:translateX(-50%);padding:1.6vh 2.4vw;border-radius:1.4vh;background:#000b;color:#fff;font:600 3.4vh system-ui,sans-serif;transition:opacity .6s}</style>
<div id="stage"><video id="v" muted autoplay playsinline></video><div id="names"></div></div><div id="tip">Premi OK per lo schermo intero</div>
<script>
const stage = document.getElementById("stage"), names = document.getElementById("names");
const fit = () => { const s = Math.min(innerWidth / 1920, innerHeight / 1080); stage.style.transform = "translate(-50%,-50%) scale(" + s + ")"; };
addEventListener("resize", fit); fit();
const v = document.getElementById("v"), tip = document.getElementById("tip"), errors = [];
addEventListener("error", (e) => errors.push(String(e.message)));
setTimeout(() => (tip.style.opacity = 0), 12000);
const full = () => { tip.style.opacity = 0; if (!document.fullscreenElement) document.documentElement.requestFullscreen().catch((e) => errors.push(String(e))); void v.play(); };
addEventListener("click", full);
let key;
addEventListener("keydown", (e) => { key = e.key + "/" + e.keyCode; if (e.key === "Enter") return full(); if (e.key.startsWith("Arrow")) { e.preventDefault(); fetch("/key", { method: "POST", body: e.key }); } });
async function play() {
  const media = new MediaSource();
  v.src = URL.createObjectURL(media);
  await new Promise((r) => media.addEventListener("sourceopen", r, { once: true }));
  const buffer = media.addSourceBuffer('video/mp4; codecs="avc1.640029"');
  const settled = () => new Promise((r, no) => { buffer.addEventListener("updateend", r, { once: true }); buffer.addEventListener("error", no, { once: true }); });
  const reader = (await fetch("/video")).body.getReader();
  moments = [];
  void v.play();
  for (;;) {
    const { done, value } = await reader.read();
    if (done) return;
    const wait = settled(); buffer.appendBuffer(value); await wait;
    if (!buffer.buffered.length) continue;
    const end = buffer.buffered.end(buffer.buffered.length - 1), start = buffer.buffered.start(0);
    if (end - v.currentTime > 2) v.currentTime = end - 0.5;
    if (v.currentTime - start > 20) { const w = settled(); buffer.remove(start, v.currentTime - 8); await w; }
  }
}
(async () => { for (;;) { try { await play(); } catch (e) { errors.push(String(e)); } await new Promise((r) => setTimeout(r, 1000)); } })();
// The names, written over the frame they belong to.
let moments = [], shown;
const plates = new Map();
const title = (p) => p.lead ? p.project || p.name : p.name.split("·").pop();
function write({ people }) {
  const here = new Set();
  for (const p of people) {
    here.add(p.id);
    let plate = plates.get(p.id);
    if (!plate) { plate = document.createElement("div"); names.append(plate); plates.set(p.id, plate); }
    const text = (p.state === "waiting" ? "✋ " : "") + title(p), look = "who " + p.state + (p.lead ? " lead" : "");
    if (plate.className !== look) plate.className = look;
    if (plate.said !== text) {
      plate.said = plate.textContent = text;
      plate.style.fontSize = "38px";
      // Over the plate drawn in the video, whatever the name's length.
      plate.style.minWidth = p.w + 8 + "px";
      const wide = plate.offsetWidth;
      if (wide > 256) plate.style.fontSize = Math.max(24, Math.floor(38 * 226 / (wide - 34))) + "px";
      plate.half = plate.offsetWidth / 2;
    }
    if (p.lead && p.state !== "waiting") plate.style.borderColor = p.color || "";
    else plate.style.borderColor = "";
    const x = Math.max(4, Math.min(1916 - plate.half * 2, p.x - plate.half));
    plate.style.transform = "translate(" + x + "px," + Math.max(30, p.y) + "px)";
  }
  for (const [id, plate] of plates) if (!here.has(id)) { plate.remove(); plates.delete(id); }
}
setInterval(async () => {
  try { const got = await (await fetch("/names?after=" + (moments.length ? moments[moments.length - 1].t : -1))).json(); if (got.length && moments.length && got[0].t < moments[moments.length - 1].t) moments = []; moments.push(...got); if (moments.length > 200) moments.splice(0, moments.length - 200); } catch {}
}, 400);
(function follow() {
  requestAnimationFrame(follow);
  let now; for (const m of moments) { if (m.t > v.currentTime) break; now = m; }
  if (now && now !== shown) write((shown = now));
})();
let last = { t: performance.now(), n: 0, d: 0 };
setInterval(() => {
  const q = v.getVideoPlaybackQuality(), t = performance.now(), b = v.buffered;
  fetch("/report", { method: "POST", body: JSON.stringify({ page: [innerWidth, innerHeight], full: !!document.fullscreenElement, video: [v.videoWidth, v.videoHeight], fps: +((q.totalVideoFrames - last.n) / (t - last.t) * 1000).toFixed(1), dropped: q.droppedVideoFrames - last.d, behind: b.length ? +(b.end(b.length - 1) - v.currentTime).toFixed(2) : null, paused: v.paused, key, errors: errors.splice(0) }) }).catch(() => {});
  last = { t, n: q.totalVideoFrames, d: q.droppedVideoFrames };
}, 5000);
let version;
setInterval(async () => { try { const now = await (await fetch("/version")).text(); if (version && now !== version) location.reload(); version = now; } catch {} }, 3000);
</script></html>`;
const version = String(Date.now());

const server = Bun.serve({
  hostname: bind, port: Number(port), idleTimeout: 0,
  async fetch(request, server) {
    if (!allowed.includes(server.requestIP(request)?.address ?? "")) return new Response(null, { status: 403 });
    const { pathname } = new URL(request.url), post = request.method === "POST";
    if (post && pathname === "/report") {
      console.log(`${new Date().toLocaleTimeString("it")} ${await request.text()} | PC ${frames ? (cost / frames).toFixed(1) : "-"} ms a frame, ${((cost / Math.max(1, performance.now() - handled)) * 100).toFixed(0)}% of a core, ${viewers} watching, floor ${office.floor() + 1}/${office.floors()}`);
      cost = frames = 0; handled = performance.now();
      return new Response(null, { status: 204 });
    }
    if (post && pathname === "/key") { press((await request.text()).slice(0, 20)); return new Response(null, { status: 204 }); }
    if (request.method !== "GET") return new Response(null, { status: 405 });
    if (pathname === "/") return new Response(page, { headers: { "content-type": "text/html; charset=utf-8", "cache-control": "no-store" } });
    if (pathname === "/names") {
      const after = Number(new URL(request.url).searchParams.get("after"));
      const newest = moments[moments.length - 1]?.t ?? 0;
      return Response.json(after > newest ? moments : moments.filter((m) => m.t > after));
    }
    if (pathname === "/version") return new Response(version);
    if (pathname === "/video") return video(request.signal);
    return new Response(null, { status: 404 });
  },
});
console.log(`open at ${server.url}`);
