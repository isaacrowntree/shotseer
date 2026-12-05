// Frosted masthead once scrolled; the hero window flattens as it scrolls into view; the main Download
// button points at the visitor's platform; the tour's pinned window follows the chapter on screen.
(() => {
  const reduce = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const head = document.querySelector(".masthead");
  const hero = document.querySelector(".window--hero");
  let ticking = false;
  const onScroll = () => {
    if (ticking) return;
    ticking = true;
    requestAnimationFrame(() => {
      head.classList.toggle("scrolled", scrollY > 24);
      if (hero && !reduce) {
        const t = Math.min(1, scrollY / 420);
        hero.style.transform = `perspective(1800px) rotateX(${9 * (1 - t)}deg) scale(${0.965 + 0.035 * t})`;
      }
      ticking = false;
    });
  };
  addEventListener("scroll", onScroll, { passive: true });
  onScroll();

  const ua = navigator.userAgent;
  const phone = /Android|iPhone|iPad|iPod/i.test(ua);
  const os = phone ? null : /Windows/i.test(ua) ? "windows" : /Mac OS X|Macintosh/i.test(ua) ? "mac" : /Linux|X11/i.test(ua) ? "linux" : null;
  const btn = document.getElementById("primary-dl");
  const note = document.getElementById("dl-note");
  if (os === "windows") {
    btn.textContent = "Download for Windows";
    btn.href = "https://github.com/isaacrowntree/siftshot/releases/latest/download/SiftshotApp-win-Setup.exe";
    note.textContent = "Free. Windows 10 and 11, x64. Installs without admin and updates itself.";
  } else if (os === "mac") {
    btn.textContent = "Get it for Mac";
    note.textContent = "Apple silicon, macOS 14+. Builds on your Mac with one command.";
  } else if (os === "linux") {
    btn.textContent = "Get the command line";
    note.textContent = "Free. The desktop app is for Windows and Mac.";
  }
  document.querySelector(`.platform[data-os="${os}"]`)?.classList.add("current");

  // Tour: whichever chapter crosses the middle of the screen picks the window's screenshot.
  const steps = [...document.querySelectorAll(".step")];
  const shots = [...document.querySelectorAll(".shot")];
  const dots = [...document.querySelectorAll(".tour__dots li")];
  const glow = document.querySelector(".tour__glow");
  if (steps.length && "IntersectionObserver" in window) {
    const show = (n) => {
      steps.forEach((s, i) => s.classList.toggle("is-on", i === n));
      shots.forEach((s, i) => s.classList.toggle("is-on", i === n));
      dots.forEach((d, i) => d.classList.toggle("is-on", i === n));
      if (glow) glow.style.backgroundColor = steps[n].dataset.glow;
    };
    const io = new IntersectionObserver((es) => es.forEach((e) => e.isIntersecting && show(+e.target.dataset.step)),
      { rootMargin: "-45% 0px -45% 0px" });
    steps.forEach((s) => io.observe(s));
  }
})();
