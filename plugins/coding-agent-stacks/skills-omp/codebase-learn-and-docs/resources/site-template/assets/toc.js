const sections = [...document.querySelectorAll('main h2[id]')];
const navLinks = [...document.querySelectorAll('.toc a, .mobile-toc a')];
let queued = false;
let active = null;

function update() {
  queued = false;
  const header = document.querySelector('header');
  const offset = (getComputedStyle(header).position === 'sticky' ? header.offsetHeight : 0) + 28;
  const next = sections.findLast(section => section.getBoundingClientRect().top <= offset)?.id ?? null;
  if (active === next) return;
  active = next;
  for (const link of navLinks) {
    if (link.hash === '#' + active) link.setAttribute('aria-current', 'true');
    else link.removeAttribute('aria-current');
  }
}

function schedule() {
  if (!queued) {
    queued = true;
    requestAnimationFrame(update);
  }
}

for (const link of document.querySelectorAll('.mobile-toc a')) {
  link.addEventListener('click', () => {
    link.closest('details').open = false;
  });
}

window.addEventListener('scroll', schedule, { passive: true });
window.addEventListener('resize', schedule);
window.addEventListener('hashchange', schedule);
window.addEventListener('load', schedule);
schedule();
