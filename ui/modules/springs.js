export const prefersReducedMotion = () =>
  Boolean(window.matchMedia?.("(prefers-reduced-motion: reduce)")?.matches);

// Material 3 Expressive Spring Physics Tokens (k = stiffness, zeta = damping ratio)
export const M3_SPRINGS = {
  fastSpatial: { k: 800, zeta: 0.72 },
  smoothSpatial: { k: 340, zeta: 0.90 },
  smoothWidth: { k: 500, zeta: 1.0 },
  notchSpatial: { k: 520, zeta: 0.92 },
  fastModeMorph: { k: 620, zeta: 0.92 },
  scrimFast: { k: 1500, zeta: 1.0 },
  stack3dSpatial: { k: 135, zeta: 0.88 },
  stack3dScrub: { k: 240, zeta: 0.90 },
  stack3dEffects: { k: 210, zeta: 1.0 },
  defaultSpatial: { k: 380, zeta: 0.80 },
  slowSpatial: { k: 260, zeta: 0.86 },
  defaultEffects: { k: 1200, zeta: 1.0 },
  slowEffects: { k: 520, zeta: 1.0 },
};

export const tabSpring = {
  x: { cur: 4, vel: 0, tgt: 4 },
  w: { cur: 140, vel: 0, tgt: 140 },
  lift: { cur: 0, vel: 0, tgt: 0 },
  gliding: false,
  initialized: false,
  rafId: 0,
  lastMs: 0,
};

export function animateReveal(el, fromTransform, duration = 340) {
  if (!el || prefersReducedMotion()) return;
  el.getAnimations?.().forEach((a) => a.cancel());
  el.animate(
    [
      { opacity: 0, transform: fromTransform },
      { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
    ],
    { duration, easing: "cubic-bezier(0.22, 1, 0.36, 1)" }
  );
}

export function animateHiddenToggle(el, shouldShow, fromTransform = "translate3d(0, -6px, 0) scale(0.985)", duration = 240) {
  if (!el) return;
  const wasHidden = el.classList.contains("hidden");
  el.classList.toggle("hidden", !shouldShow);
  if (shouldShow && wasHidden) {
    animateReveal(el, fromTransform, duration);
  }
}

export function animateCardCascade(container) {
  if (!container || prefersReducedMotion()) return;
  const cards = Array.from(container.querySelectorAll(".glass-card, .drawer-card"))
    .filter((el) => !el.classList.contains("hidden") && el.offsetParent !== null)
    .slice(0, 4);
  cards.forEach((card, idx) => {
    card.getAnimations?.().forEach((a) => a.cancel());
    card.animate(
      [
        { opacity: 0.72, transform: "translate3d(0, 9px, 0) scale(0.992)" },
        { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
      ],
      {
        duration: 280,
        delay: idx * 26,
        easing: "cubic-bezier(0.22, 1, 0.36, 1)",
        fill: "backwards",
      }
    );
  });
}

export function stepM3Spring(ax, spec, dt) {
  if (prefersReducedMotion()) {
    ax.cur = ax.tgt;
    ax.vel = 0;
    return;
  }
  const c = 2 * spec.zeta * Math.sqrt(spec.k);
  const acc = -spec.k * (ax.cur - ax.tgt) - c * ax.vel;
  ax.vel += acc * dt;
  ax.cur += ax.vel * dt;
}

export function stepSpring(axis, omega, dt, eps) {
  if (prefersReducedMotion()) {
    axis.cur = axis.tgt;
    axis.vel = 0;
    return false;
  }
  const diff = axis.cur - axis.tgt;
  if (Math.abs(diff) <= eps && Math.abs(axis.vel) <= eps * 4) {
    axis.cur = axis.tgt;
    axis.vel = 0;
    return false;
  }
  const exp = Math.exp(-omega * dt);
  const term = axis.vel + omega * diff;
  axis.cur = axis.tgt + (diff + term * dt) * exp;
  axis.vel = (axis.vel - term * omega * dt) * exp;
  return true;
}

export function updateRangeFill(input) {
  const min = parseFloat(input.min);
  const max = parseFloat(input.max);
  const val = parseFloat(input.value);
  const pct = max > min ? ((val - min) / (max - min)) * 100 : 0;
  input.style.setProperty("--pct", `${Math.max(0, Math.min(100, pct)).toFixed(2)}%`);
}

export function clampFloatingRect(el, margin = 12) {
  if (!el || el.classList.contains("hidden")) return;
  const rect = el.getBoundingClientRect();
  if (!rect.width || !rect.height) return;
  const vw = window.innerWidth;
  const vh = window.innerHeight;
  let left = rect.left;
  let top = rect.top;
  if (rect.right > vw - margin) left = Math.max(margin, vw - margin - rect.width);
  if (rect.bottom > vh - margin) top = Math.max(margin, vh - margin - rect.height);
  if (left < margin) left = margin;
  if (top < margin) top = margin;
  if (Math.abs(left - rect.left) > 1 || Math.abs(top - rect.top) > 1) {
    el.style.left = `${Math.round(left)}px`;
    el.style.top = `${Math.round(top)}px`;
    el.style.right = "auto";
    el.style.bottom = "auto";
  }
}
