<script lang="ts">
  // The clip player: native playback when the webview decodes the codec, otherwise a live preview
  // stream (ffmpeg on the GPU → fragmented MP4 → Media Source Extensions) for footage no browser
  // plays (Sony 10-bit 4:2:2 HEVC). Scrub previews come from a storyboard sprite of keyframes.
  // Keys (lib/keys.ts, scope "video", while the player has focus): Space/K play · J/L ±5 s · Shift+←/→
  // ±10 s · , . frame step · Shift+, / Shift+. speed · Home/End · M mute · ↑/↓ volume. Digits rate the
  // clip and ←/→ go to the previous/next shot, as everywhere; F is the app's full screen.
  import { onDestroy, onMount } from "svelte";
  import { commands } from "../lib/bindings";
  import { app } from "../lib/state.svelte"; // stream ONBOARD: the install offer
  import { problemText } from "../lib/messages.svelte";
  import { bind } from "../lib/keys";
  import { kbd } from "../lib/format";
  import type { PlayerSource, Storyboard } from "../lib/types";

  /** `start`: seconds to open at (a clip found by what's in it, G-X5). */
  let { path, poster, start = 0 }: { path: string; poster: string; start?: number } = $props();

  let box: HTMLDivElement;
  let video: HTMLVideoElement;
  let bar: HTMLDivElement;
  let src = $state<PlayerSource | null>(null);
  let error = $state<string | null>(null);
  let preview = $state(false); // playing the live preview stream
  let paused = $state(true);
  // Whether playback should be running (play pressed, not paused since): kept across a switch to the
  // preview stream, which reloads the element (and a reload pauses it).
  let playing = false;
  let time = $state(0);
  let duration = $state(0);
  let volume = $state(1);
  let muted = $state(false);
  let rate = $state(1);
  let buffered = $state<[number, number][]>([]);
  let waiting = $state(false);
  let hover = $state<number | null>(null); // 0..1 over the bar
  let dragging = $state(false);
  let controls = $state(true);
  let speedOpen = $state(false);
  let story = $state<Storyboard | null>(null);
  let full = $state(false);
  const RATES = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];

  // ---------- live preview stream (Media Source Extensions) ----------
  let ms: MediaSource | null = null;
  let sb: SourceBuffer | null = null;
  let msUrl: string | null = null;
  let abort: AbortController | null = null;
  let streamGen = 0;
  // The running stream: where it started and how far its own data reaches (null once it ended).
  let live: { gen: number; from: number; head: number } | null = null;
  let destroyed = false;
  const AHEAD = 90, KEEP_BEHIND = 30, KEEP_AHEAD = 120;

  const idle = (b: SourceBuffer) => (b.updating ? new Promise<void>((r) => b.addEventListener("updateend", () => r(), { once: true })) : Promise.resolve());
  const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
  /** Whether `t` is buffered (read from the element itself, never a stale copy). */
  function isBuffered(t: number) {
    const b = video?.buffered;
    if (!b) return false;
    for (let i = 0; i < b.length; i++) if (t >= b.start(i) - 0.05 && t < b.end(i) - 0.2) return true;
    return false;
  }

  /** Switch to the preview stream, from `at` seconds, playing if `play`. */
  function startPreview(at = 0, play = false) {
    if (!src || destroyed) return;
    preview = true;
    if (msUrl) URL.revokeObjectURL(msUrl);
    const m = (ms = new MediaSource());
    msUrl = URL.createObjectURL(m);
    video.src = msUrl; // reloads the element: paused, at 0
    if (at > 0) video.currentTime = at; // where playback starts once the stream has data
    if (play) video.play().catch(() => {});
    m.addEventListener("sourceopen", () => {
      if (msUrl) { URL.revokeObjectURL(msUrl); msUrl = null; } // attached: the URL isn't needed any more
      if (destroyed || ms !== m || !src) return;
      m.duration = src.info.duration || 1;
      sb = m.addSourceBuffer(`video/mp4; codecs="avc1.640028${src.info.has_audio ? ", mp4a.40.2" : ""}"`);
      sb.mode = "segments";
      want(video.currentTime || 0);
    }, { once: true });
  }

  /** Make sure `t` is (or is about to be) buffered: start a stream there unless one already covers it. */
  function want(t: number) {
    if (!preview || !sb || destroyed || isBuffered(t)) return;
    if (live && t >= live.from - 0.1 && t <= live.head + 2) return; // the running stream is about to get there
    stream(t);
  }

  /** Drop what's far from the playhead (memory, MSE quota); `tight` after a quota error. */
  async function evict(tight = false) {
    if (!sb) return false;
    const t = video.currentTime, b = sb.buffered;
    const lo = t - (tight ? 5 : KEEP_BEHIND), hi = t + (tight ? AHEAD + 5 : KEEP_AHEAD);
    const cuts: [number, number][] = [];
    for (let i = 0; i < b.length; i++) {
      if (b.start(i) < lo) cuts.push([b.start(i), Math.min(b.end(i), lo)]);
      if (b.end(i) > hi) cuts.push([Math.max(b.start(i), hi), b.end(i)]);
    }
    let removed = false;
    for (const [a, z] of cuts) {
      if (z - a < 0.5 || !sb) continue;
      await idle(sb);
      try { sb.remove(a, z); removed = true; } catch { return removed; }
      await idle(sb);
    }
    return removed;
  }

  /** Append one chunk, making room when the buffer is full. */
  async function append(gen: number, chunk: Uint8Array) {
    for (;;) {
      if (gen !== streamGen || !sb) return;
      await idle(sb);
      if (gen !== streamGen || !sb) return;
      try { sb.appendBuffer(chunk as BufferSource); await idle(sb); return; } catch (e) {
        if ((e as DOMException).name !== "QuotaExceededError") throw e;
      }
      // Full: drop what's behind (and far ahead of) the playhead; if nothing can go, wait for playback.
      if (!(await evict(true))) await sleep(500);
    }
  }

  /** (Re)start the preview stream at `from` seconds and feed it to the buffer as it arrives. */
  async function stream(from: number) {
    if (!src || !sb || destroyed) return;
    from = Math.max(0, Math.floor(from * 10) / 10); // where the server starts
    const gen = ++streamGen;
    abort?.abort();
    const ctl = (abort = new AbortController());
    live = { gen, from, head: from };
    waiting = true;
    try {
      await idle(sb);
      if (gen !== streamGen) return;
      try { sb.abort(); } catch { /* not open: nothing to reset */ } // reset the parser: the new stream starts with its own header
      const res = await fetch(`${src.live_url}&s=${from}`, { signal: ctl.signal });
      if (!res.ok || !res.body) throw new Error(res.status === 503 ? "No way to play this clip on this computer (ffmpeg found no working encoder)." : `Preview stream failed (${res.status}).`);
      const reader = res.body.getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (gen !== streamGen || destroyed) return;
        if (done) break;
        // Don't run too far ahead of the playhead (memory), but keep a generous cushion.
        while (gen === streamGen && live && live.head - video.currentTime > AHEAD) await sleep(400);
        if (gen !== streamGen || !sb) return;
        await evict();
        await append(gen, value);
        if (gen !== streamGen || !sb || !live) return;
        // How far this stream's own contiguous data now reaches.
        const b = sb.buffered;
        for (let i = 0; i < b.length; i++) if (b.start(i) <= live.head + 0.25 && b.end(i) >= live.head) live.head = b.end(i);
        refreshBuffered();
      }
      // The clip's end reached: say so, so playback ends there instead of waiting for more.
      // (A later append, after a seek, reopens the source by itself.)
      live = null;
      if (!sb) return;
      await idle(sb);
      if (gen === streamGen && ms?.readyState === "open" && sb && !sb.updating) { try { ms.endOfStream(); } catch { /* closed */ } }
    } catch (e) {
      if ((e as Error).name !== "AbortError" && gen === streamGen && !destroyed) error = String((e as Error).message ?? e);
    } finally {
      if (gen === streamGen) { waiting = false; if (live?.gen === gen) live = null; }
    }
  }

  // ---------- lifecycle ----------
  onMount(async () => {
    box.focus({ preventScroll: true });
    try {
      const s = await commands.videoSource(path);
      if (destroyed) return;
      src = s;
    } catch (e) { if (!destroyed) error = problemText(e, "play this clip"); return; }
    duration = src.info.duration;
    // Unprobed (no ffprobe): the webview tries the file itself and reports the duration (J11-04).
    const native = !src.info.needs_preview && !!src.info.mime && (src.unprobed || video.canPlayType(src.info.mime) !== "");
    if (native) {
      video.src = src.file_url;
      if (start > 0) video.addEventListener("loadedmetadata", () => seek(start), { once: true });
    } else startPreview(start);
    try { const st = await commands.videoStoryboard(path); if (!destroyed) story = st; } catch { /* scrubbing works without thumbnails */ }
  });
  onDestroy(() => {
    destroyed = true;
    abort?.abort();
    streamGen++;
    live = null;
    clearTimeout(seekTimer);
    if (video) { video.pause(); video.removeAttribute("src"); video.load(); }
    if (ms && ms.readyState === "open") { try { ms.endOfStream(); } catch { /* closed */ } }
    if (msUrl) { URL.revokeObjectURL(msUrl); msUrl = null; }
    ms = null; sb = null;
    clearTimeout(hideTimer);
  });

  // If the webview turns out not to decode the clip after all (it may fail on the first frame or
  // mid-clip), fall back to the preview stream where it was, still playing if it was.
  function onError() {
    if (destroyed) return;
    // stream ONBOARD (J11-04): without ffmpeg there's no preview stream to fall back on: say why, offer it.
    if (!preview && src && !src.ffmpeg) { needsVideo = true; error = "This system can't play this clip by itself. Playing it needs video support (ffmpeg, about 80 MB)."; }
    else if (!preview && src) { error = null; startPreview(time, playing); }
    else if (!error) error = "This clip can't be played.";
  }
  let needsVideo = $state(false);

  function refreshBuffered() {
    const b = video?.buffered;
    if (!b) return;
    buffered = Array.from({ length: b.length }, (_, i) => [b.start(i), b.end(i)] as [number, number]);
  }

  // ---------- actions ----------
  function toggle() { if (video.paused) video.play().catch(() => {}); else video.pause(); poke(); }
  // Preview mode: a seek somewhere not buffered starts an ffmpeg, so rapid seeks (held keys) settle
  // for 150 ms first; the target shows at once and further relative seeks build on it.
  let seekTo: number | null = null;
  let seekTimer: ReturnType<typeof setTimeout> | undefined;
  const now = () => seekTo ?? video.currentTime;
  function seek(t: number) {
    const d = duration || video.duration || 0;
    t = Math.max(0, Math.min(d ? d - 0.05 : t, t));
    time = t;
    clearTimeout(seekTimer);
    if (preview && !isBuffered(t)) {
      seekTo = t;
      seekTimer = setTimeout(() => { seekTo = null; video.currentTime = t; }, 150);
    } else {
      seekTo = null;
      video.currentTime = t; // a preview stream, if one is needed, starts from `seeking`
    }
    poke();
  }
  // The preview stream is re-encoded at 25 fps whatever the source.
  const fps = () => (preview ? 25 : src?.info.fps || 25);
  function frame(dir: number) { video.pause(); seek(now() + dir / fps()); }
  function setRate(r: number) { rate = video.playbackRate = r; speedOpen = false; poke(); }
  function setVolume(v: number) { volume = video.volume = Math.max(0, Math.min(1, v)); muted = video.muted = volume === 0; poke(); }
  function toggleMute() { muted = video.muted = !video.muted; if (!muted && volume === 0) setVolume(0.5); poke(); }
  async function toggleFull() {
    try { if (document.fullscreenElement) await document.exitFullscreen(); else await box.requestFullscreen(); } catch { /* not allowed here */ }
  }

  // The table's video keys act here (App dispatches them only while focus is in a player).
  onMount(() => bind({
    "video-play": () => { toggle(); },
    "video-back": () => { seek(now() - 5); },
    "video-forward": () => { seek(now() + 5); },
    "video-skip-back": () => { seek(now() - 10); },
    "video-skip-forward": () => { seek(now() + 10); },
    "video-frame-back": () => { frame(-1); },
    "video-frame-next": () => { frame(1); },
    "video-faster": () => { setRate(RATES[Math.min(RATES.length - 1, RATES.indexOf(rate) + 1)] ?? 1); },
    "video-slower": () => { setRate(RATES[Math.max(0, RATES.indexOf(rate) - 1)] ?? 1); },
    "video-start": () => { seek(0); },
    "video-end": () => { seek(duration); },
    "video-mute": () => { toggleMute(); },
    "video-louder": () => { setVolume(volume + 0.05); },
    "video-quieter": () => { setVolume(volume - 0.05); },
  }));

  // ---------- the bar ----------
  const at = (e: PointerEvent) => { const r = bar.getBoundingClientRect(); return Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)); };
  function down(e: PointerEvent) {
    dragging = true;
    bar.setPointerCapture(e.pointerId);
    hover = at(e);
    if (!preview) seek(hover * duration); // native: scrub live
  }
  function move(e: PointerEvent) {
    hover = at(e);
    if (dragging && !preview) seek(hover * duration);
  }
  function up(e: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    seek(at(e) * duration); // preview stream: one seek on release
  }

  // Storyboard tile for a moment in the clip.
  function tile(t: number) {
    if (!story || !src) return null;
    const i = Math.min(story.count - 1, Math.floor(t / story.interval));
    return { x: (i % story.cols) * story.tile_w, y: Math.floor(i / story.cols) * story.tile_h };
  }

  // ---------- controls fade while playing ----------
  let hideTimer: ReturnType<typeof setTimeout> | undefined;
  function poke() {
    controls = true;
    clearTimeout(hideTimer);
    hideTimer = setTimeout(() => { if (!video?.paused && !speedOpen && !dragging) controls = false; }, 2500);
  }

  // Hidden controls don't take the pointer (so a click on the picture plays/pauses rather than hitting an
  // invisible button), which means the move that brings them back lands on the video even when it's over
  // the bar. That move is a hover of the bar too: the time and thumbnail show at once, as on YouTube,
  // rather than on the next move. Off the bar, a hover the bar never saw leave is cleared here.
  function pointerMoved(e: PointerEvent) {
    const wasHidden = !controls;
    poke();
    if (!bar || dragging) return;
    const r = bar.getBoundingClientRect();
    const over = e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom;
    if (over && wasHidden) hover = at(e);
    else if (!over) hover = null;
  }

  const clock = (s: number) => {
    if (!isFinite(s)) s = 0;
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = Math.floor(s % 60);
    return h ? `${h}:${String(m).padStart(2, "0")}:${String(sec).padStart(2, "0")}` : `${m}:${String(sec).padStart(2, "0")}`;
  };
</script>

<svelte:document onfullscreenchange={() => (full = document.fullscreenElement === box)} />

<!-- A media player has its own keys while focused (the table's "video" scope). -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (the player takes keys while focused: J/K/L, M, arrows) -->
<div class="player" class:hide={!controls} bind:this={box} tabindex="0" role="region" aria-label="Video player"
  onpointermove={pointerMoved} onpointerleave={() => { if (!video?.paused) controls = false; }}>
  <!-- preload="metadata", not "auto": with "auto" WebKitGTK plays a clip of known length through GStreamer's
       on-disk download buffer, which can report a near-empty buffer mid-clip after the whole file has
       arrived; WebKit then pauses "for buffering" and, with playback paused, the level never moves again
       (the clip sits at "waiting"). Without it the clip plays from an in-memory buffer that fills from the
       network whatever playback does. The poster stands in for the first frame; play buffers as usual. -->
  <!-- svelte-ignore a11y_media_has_caption (the camera's own clips have no captions to show) -->
  <video bind:this={video} {poster} preload="metadata" playsinline
    onclick={toggle} ondblclick={toggleFull}
    onplay={() => { paused = false; playing = true; poke(); }} onpause={() => { paused = true; playing = false; controls = true; }}
    ontimeupdate={() => { if (!dragging && seekTo === null && video.readyState > 0) time = video.currentTime; }}
    ondurationchange={() => { if (isFinite(video.duration) && video.duration > 0) duration = video.duration; }}
    onprogress={refreshBuffered} onwaiting={() => { waiting = true; if (!video.seeking) want(video.currentTime); }} onplaying={() => (waiting = false)} oncanplay={() => (waiting = false)}
    onseeking={() => want(video.currentTime)}
    onerror={onError}></video>

  {#if waiting && !error}<div class="spin" aria-hidden="true"></div>{/if}
  {#if error}<div class="err" role="alert">{error}{#if needsVideo}<button class="btn" type="button" id="install-video" onclick={() => app.comp.show()}>Install video support…</button>{/if}</div>{/if}
  {#if paused && !error && !waiting}
    <button class="big" type="button" aria-label="Play" onclick={toggle}><svg viewBox="0 0 24 24"><path d="M8 5v14l11-7z" /></svg></button>
  {/if}

  <div class="controls" role="group" aria-label="Playback">
    <div class="bar" bind:this={bar} role="slider" tabindex="-1" aria-label={`Seek (${kbd("video-back")} / ${kbd("video-forward")}: 5 s)`} title={`${kbd("video-back")} / ${kbd("video-forward")}: back / forward 5 s`} aria-valuemin={0} aria-valuemax={Math.round(duration)} aria-valuenow={Math.round(time)}
      onpointerdown={down} onpointermove={move} onpointerup={up} onpointerleave={() => { if (!dragging) hover = null; }}>
      <div class="track">
        {#each buffered as [a, b] (a)}<span class="buf" style:left={`${(100 * a) / (duration || 1)}%`} style:width={`${(100 * (b - a)) / (duration || 1)}%`}></span>{/each}
        <span class="played" style:width={`${(100 * (dragging && hover !== null ? hover * duration : time)) / (duration || 1)}%`}></span>
        {#if hover !== null}<span class="hoverline" style:left={`${hover * 100}%`}></span>{/if}
      </div>
      <span class="knob" style:left={`${(100 * (dragging && hover !== null ? hover * duration : time)) / (duration || 1)}%`}></span>
      {#if hover !== null}
        {@const t = hover * duration}
        {@const pos = tile(t)}
        <div class="peek" style:left={`clamp(${(story?.tile_w ?? 60) / 2 + 4}px, ${hover * 100}%, calc(100% - ${(story?.tile_w ?? 60) / 2 + 4}px))`}>
          {#if pos && story && src}
            <div class="thumb" style:width={`${story.tile_w}px`} style:height={`${story.tile_h}px`}
              style:background-image={`url("${src.story_url}")`} style:background-position={`-${pos.x}px -${pos.y}px`}></div>
          {/if}
          <span class="when">{clock(t)}</span>
        </div>
      {/if}
    </div>

    <div class="row">
      <button type="button" class="ctl" aria-label={paused ? "Play" : "Pause"} title={`${paused ? "Play" : "Pause"} (${kbd("video-play")})`} onclick={toggle}>
        {#if paused}<svg viewBox="0 0 24 24"><path d="M8 5v14l11-7z" /></svg>{:else}<svg viewBox="0 0 24 24"><path d="M6 5h4v14H6zM14 5h4v14h-4z" /></svg>{/if}
      </button>
      <button type="button" class="ctl" aria-label="Previous frame" title={`Previous frame (${kbd("video-frame-back")})`} onclick={() => frame(-1)}><svg viewBox="0 0 24 24"><path d="M7 6h2v12H7zM19 6v12l-8.5-6z" /></svg></button>
      <button type="button" class="ctl" aria-label="Next frame" title={`Next frame (${kbd("video-frame-next")})`} onclick={() => frame(1)}><svg viewBox="0 0 24 24"><path d="M15 6h2v12h-2zM5 6v12l8.5-6z" /></svg></button>
      <div class="vol">
        <button type="button" class="ctl" aria-label={muted ? "Unmute" : "Mute"} title={`${muted ? "Unmute" : "Mute"} (${kbd("video-mute")})`} onclick={toggleMute}>
          {#if muted || volume === 0}<svg viewBox="0 0 24 24"><path d="M4 9v6h4l5 5V4L8 9zM16 9l5 6M21 9l-5 6" stroke="currentColor" stroke-width="2" fill="none" /></svg>
          {:else}<svg viewBox="0 0 24 24"><path d="M4 9v6h4l5 5V4L8 9z" /><path d="M16 8.5a5 5 0 0 1 0 7M18.5 6a8.5 8.5 0 0 1 0 12" stroke="currentColor" stroke-width="2" fill="none" /></svg>{/if}
        </button>
        <input type="range" min="0" max="1" step="0.01" aria-label="Volume" value={muted ? 0 : volume} oninput={(e) => setVolume(Number((e.target as HTMLInputElement).value))} />
      </div>
      <span class="time num">{clock(dragging && hover !== null ? hover * duration : time)} / {clock(duration)}</span>
      <span class="spacer"></span>
      {#if preview}<span class="badge" title="This camera's footage (e.g. 10-bit 4:2:2 HEVC) isn't playable directly, so Shotseer plays a 720p preview made on the fly. The file itself is untouched.">Preview</span>{/if}
      <div class="speed">
        <button type="button" class="ctl text" aria-haspopup="menu" aria-expanded={speedOpen} title={`Speed (${kbd("video-slower")} / ${kbd("video-faster")})`} onclick={() => { speedOpen = !speedOpen; poke(); }}>{rate === 1 ? "1×" : `${rate}×`}</button>
        {#if speedOpen}
          <div class="menu" role="menu">
            {#each RATES as r (r)}<button type="button" role="menuitemradio" aria-checked={r === rate} onclick={() => setRate(r)}>{r === 1 ? "Normal" : `${r}×`}</button>{/each}
          </div>
        {/if}
      </div>
      <button type="button" class="ctl" aria-label={full ? "Exit full screen" : "Full screen"} title={full ? "Exit full screen" : "Full screen (double-click the clip)"} onclick={toggleFull}>
        {#if full}<svg viewBox="0 0 24 24"><path d="M9 4v5H4M15 4v5h5M9 20v-5H4M15 20v-5h5" stroke="currentColor" stroke-width="2" fill="none" /></svg>
        {:else}<svg viewBox="0 0 24 24"><path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5" stroke="currentColor" stroke-width="2" fill="none" /></svg>{/if}
      </button>
    </div>
  </div>
</div>

<style>
  .player { position: relative; width: 100%; height: 100%; background: #000; outline: none; overflow: hidden; display: grid; place-items: center; }
  /* Stream F: the focused player shows it (inside its edge, which is the stage's). */
  .player:focus-visible { outline: 2px solid var(--stage-focus); outline-offset: -2px; }
  .player.hide { cursor: none; }
  video { width: 100%; height: 100%; object-fit: contain; display: block; }
  .big { position: absolute; width: 72px; height: 72px; border-radius: 50%; border: 0; background: oklch(0.15 0 0 / 0.6); color: #fff; display: grid; place-items: center; cursor: default; backdrop-filter: blur(6px); }
  .big svg { width: 34px; height: 34px; fill: currentColor; margin-left: 4px; }
  .big { transition: background var(--t-quick) var(--ease-out), color var(--t-quick) var(--ease-out); }
  .big:hover { background: var(--stage-fg); color: var(--stage-well); }
  .spin { position: absolute; width: 44px; height: 44px; border-radius: 50%; border: 3px solid oklch(1 0 0 / 0.25); border-top-color: #fff; animation: spin var(--t-spin) linear infinite; /* motion: loader */ pointer-events: none; }
  @keyframes spin { to { transform: rotate(360deg); } }
  .err { position: absolute; max-width: 60ch; padding: 12px 16px; border-radius: var(--r3); background: oklch(0.2 0 0 / 0.9); color: #fff; text-align: center; }
  .controls { position: absolute; left: 0; right: 0; bottom: 0; padding: 28px 14px 8px; background: linear-gradient(transparent, oklch(0 0 0 / 0.7)); transition: opacity var(--t-glide) var(--ease-out); color: #fff; }
  .hide .controls { opacity: 0; pointer-events: none; }
  /* Stream F (J13-16): a control with keyboard focus never fades out. */
  .hide .controls:focus-within { opacity: 1; pointer-events: auto; }
  .bar { position: relative; height: 18px; display: flex; align-items: center; cursor: default; touch-action: none; }
  .track { position: relative; width: 100%; height: 4px; border-radius: var(--r1); background: oklch(1 0 0 / 0.25); transition: height var(--t-quick) var(--ease-out); }
  .bar:hover .track { height: 6px; }
  .buf { position: absolute; top: 0; bottom: 0; background: oklch(1 0 0 / 0.4); border-radius: var(--r1); }
  /* Neutral: on a clip, violet would read as a pick. */
  .played { position: absolute; left: 0; top: 0; bottom: 0; background: var(--stage-fg); border-radius: var(--r1); }
  .hoverline { position: absolute; top: 0; bottom: 0; width: 2px; margin-left: -1px; background: oklch(1 0 0 / 0.7); }
  .knob { position: absolute; top: 50%; width: 13px; height: 13px; margin: -6.5px 0 0 -6.5px; border-radius: 50%; background: var(--stage-fg); box-shadow: 0 1px 3px oklch(0 0 0 / 0.5); transform: scale(0); transition: transform var(--t-quick) var(--ease-out); pointer-events: none; }
  .bar:hover .knob, .player:focus-visible .knob { transform: scale(1); }
  .peek { position: absolute; bottom: 22px; transform: translateX(-50%); display: grid; justify-items: center; gap: 4px; pointer-events: none; }
  .thumb { border-radius: var(--r2); border: 2px solid #fff; background-color: #000; box-shadow: 0 6px 20px oklch(0 0 0 / 0.5); }
  .when { font: 600 var(--step--1)/1 var(--font-ui); padding: 3px 6px; border-radius: var(--r1); background: oklch(0 0 0 / 0.75); font-variant-numeric: tabular-nums; }
  .row { display: flex; align-items: center; gap: 4px; margin-top: 4px; }
  .ctl { width: 36px; height: 36px; border: 0; background: none; color: #fff; display: grid; place-items: center; border-radius: var(--r2); cursor: default; }
  .ctl svg { width: 22px; height: 22px; fill: currentColor; }
  .ctl:hover { background: oklch(1 0 0 / 0.12); }
  .ctl.text { width: auto; padding: 0 10px; font: 600 var(--step-0) var(--font-ui); }
  .vol { display: flex; align-items: center; }
  .vol input { width: 0; opacity: 0; transition: width var(--t-glide) var(--ease-out), opacity var(--t-glide) var(--ease-out); accent-color: var(--stage-fg); }
  .vol:hover input, .vol input:focus-visible { width: 80px; opacity: 1; margin-right: 6px; }
  .time { font: var(--step-0) var(--font-ui); margin-left: 6px; font-variant-numeric: tabular-nums; }
  .spacer { flex: 1; }
  .badge { font: 600 var(--step--2) var(--font-ui); letter-spacing: 0.04em; text-transform: uppercase; padding: 3px 7px; border-radius: var(--r1); background: oklch(1 0 0 / 0.14); margin-right: 6px; cursor: help; }
  .speed { position: relative; }
  .menu { position: absolute; bottom: 42px; right: 0; display: grid; min-width: 110px; padding: 6px; border-radius: var(--r3); background: oklch(0.18 0 0 / 0.95); box-shadow: 0 10px 30px oklch(0 0 0 / 0.5); }
  .menu button { text-align: left; padding: 6px 10px; border: 0; border-radius: var(--r2); background: none; color: #fff; font: var(--step-0) var(--font-ui); cursor: default; }
  .menu button:hover { background: oklch(1 0 0 / 0.1); }
  .menu button[aria-checked="true"] { color: var(--stage-fg); font-weight: 600; background: oklch(1 0 0 / 0.08); }
</style>
