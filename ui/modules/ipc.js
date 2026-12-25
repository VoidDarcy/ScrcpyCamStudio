import { animateReveal, prefersReducedMotion } from "./springs.js";

export const invoke = (...args) => window.__TAURI__.core.invoke(...args);
export const listen = (...args) => window.__TAURI__.event.listen(...args);
export const $ = (id) => document.getElementById(id);

let toastTimer = null;
let toastCloseAnim = null;

export function escapeHtml(s) {
  return String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));
}


export function askConfirm(title, message, okLabel = "Move to Recycle Bin") {
  const modal = $("confirm-modal");
  const tEl = $("confirm-modal-title");
  const mEl = $("confirm-modal-message");
  const okBtn = $("btn-confirm-ok");
  const cancelBtn = $("btn-confirm-cancel");
  if (!modal || !okBtn || !cancelBtn) {
    return Promise.resolve(true);
  }
  if (tEl) tEl.textContent = title || "Confirm";
  if (mEl) mEl.textContent = message || "";
  okBtn.textContent = okLabel;
  modal.classList.remove("hidden");
  okBtn.focus();
  return new Promise((resolve) => {
    const finish = (val) => {
      modal.classList.add("hidden");
      okBtn.onclick = null;
      cancelBtn.onclick = null;
      modal.onclick = null;
      document.removeEventListener("keydown", onKey);
      resolve(val);
    };
    const onKey = (e) => {
      if (e.key === "Escape") {
        e.preventDefault();
        finish(false);
      }
    };
    okBtn.onclick = () => finish(true);
    cancelBtn.onclick = () => finish(false);
    modal.onclick = (e) => { if (e.target === modal) finish(false); };
    document.addEventListener("keydown", onKey);
  });
}

export function showCamToast(msg) {
  const el = $("cam-toast");
  if (!el) return;
  clearTimeout(toastTimer);
  if (toastCloseAnim) {
    toastCloseAnim.cancel();
    toastCloseAnim = null;
  }
  el.getAnimations?.().forEach((a) => a.cancel());
  el.textContent = msg;
  el.classList.remove("hidden");
  animateReveal(el, "translate3d(0, -10px, 0) scale(0.94)", 280);
  toastTimer = setTimeout(() => {
    if (!prefersReducedMotion()) {
      const anim = el.animate(
        [
          { opacity: 1, transform: "translate3d(0, 0, 0) scale(1)" },
          { opacity: 0, transform: "translate3d(0, -6px, 0) scale(0.96)" },
        ],
        { duration: 200, easing: "cubic-bezier(0.4, 0, 0.2, 1)" }
      );
      toastCloseAnim = anim;
      anim.onfinish = () => {
        if (toastCloseAnim === anim) {
          toastCloseAnim = null;
          el.classList.add("hidden");
        }
      };
      anim.oncancel = () => {
        if (toastCloseAnim === anim) toastCloseAnim = null;
      };
    } else {
      el.classList.add("hidden");
    }
  }, 2600);
}
