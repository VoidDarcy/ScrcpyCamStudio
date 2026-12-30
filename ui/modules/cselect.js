export const CHEVRON_SVG = '<svg class="cselect-chevron" viewBox="0 -960 960 960"><path fill="currentColor" d="M469-358q-5-2-10-7L261-563q-9-9-8.5-21.5T262-606q9-9 21.5-9t21.5 9l175 176 176-176q9-9 21-8.5t21 9.5q9 9 9 21.5t-9 21.5L501-365q-5 5-10 7t-11 2q-6 0-11-2Z"/></svg>';
export const CHECK_SVG = '<svg class="cselect-check" viewBox="0 -960 960 960"><path fill="currentColor" d="m378-332 363-363q9-9 21.5-9t21.5 9q9 9 9 21.5t-9 21.5L399-267q-9 9-21 9t-21-9L175-449q-9-9-8.5-21.5T176-492q9-9 21.5-9t21.5 9l159 160Z"/></svg>';
export const ICON_PATH_PLAY = '<path fill="currentColor" d="M320-258v-450q0-14 9-22t21-8q4 0 8 1t8 3l354 226q7 5 10.5 11t3.5 14q0 8-3.5 14T720-458L366-232q-4 2-8 3t-8 1q-12 0-21-8t-9-22Z"/>';
export const ICON_PATH_STOP = '<path fill="currentColor" d="M240-300v-360q0-24.75 17.63-42.38Q275.25-720 300-720h360q24.75 0 42.38 17.62Q720-684.75 720-660v360q0 24.75-17.62 42.37Q684.75-240 660-240H300q-24.75 0-42.37-17.63Q240-275.25 240-300Z"/>';
export const ICON_PATH_VIDEOCAM = '<path fill="currentColor" d="M140-160q-24 0-42-18t-18-42v-520q0-24 18-42t42-18h520q24 0 42 18t18 42v215l134-134q7-7 16.5-3.46T880-649v338q0 9.92-9.5 13.46Q861-294 854-301L720-435v215q0 24-18 42t-42 18H140Z"/>';
export const ICON_FOLDER_OPEN_SVG = '<svg class="folder-icon" viewBox="0 -960 960 960" aria-hidden="true"><path fill="currentColor" d="M140-160q-23 0-41.5-18.5T80-220v-520q0-23 18-41.5T140-800h256q12.44 0 23.72 5t19.37 13.09L481-740h369q12.75 0 21.38 8.68 8.62 8.67 8.62 21.5 0 12.82-8.62 21.32-8.63 8.5-21.38 8.5H455l-60-60H140v520l90-355q5-20 21.83-32.5Q268.65-620 289-620h574q29 0 47.5 23t10.5 52l-88 339q-6 24-22 35t-41 11H140Zm63-60h572l84-340H287l-84 340Zm-63-353v-167 167Zm63 353 84-340-84 340Z"/></svg>';
export const enhancedSelects = new Map();
let selectGlobalsBound = false;
let selectSeq = 0;

export function closeAllSelects(exceptWrap = null) {
  enhancedSelects.forEach((wrap) => {
    if (wrap !== exceptWrap) {
      wrap.classList.remove("open", "drop-up");
      const trig = wrap.querySelector(".cselect-trigger");
      trig?.setAttribute("aria-expanded", "false");
      trig?.removeAttribute("aria-activedescendant");
    }
  });
}

function setActiveIndex(wrap, idx) {
  const menu = wrap.querySelector(".cselect-menu");
  const trigger = wrap.querySelector(".cselect-trigger");
  const btns = Array.from(menu.querySelectorAll(".cselect-option"));
  if (!btns.length) return -1;
  const clamped = Math.max(0, Math.min(btns.length - 1, idx));
  btns.forEach((b, i) => b.classList.toggle("active-opt", i === clamped));
  const target = btns[clamped];
  if (target?.id) trigger?.setAttribute("aria-activedescendant", target.id);
  target?.scrollIntoView({ block: "nearest" });
  return clamped;
}

export function enhanceSelect(sel) {
  if (!sel || enhancedSelects.has(sel)) return;
  sel.classList.add("cselect-native");
  const uid = sel.id || `cs-${++selectSeq}`;
  const listboxId = `cselect-lb-${uid}`;

  const wrap = document.createElement("div");
  wrap.className = "cselect";
  if (sel.id) wrap.dataset.for = sel.id;

  const trigger = document.createElement("button");
  trigger.type = "button";
  trigger.className = "cselect-trigger";
  trigger.setAttribute("aria-haspopup", "listbox");
  trigger.setAttribute("aria-expanded", "false");
  trigger.setAttribute("aria-controls", listboxId);
  trigger.innerHTML = `<span class="cselect-label"></span><span class="cselect-trigger-meta">${CHEVRON_SVG}</span>`;

  const menu = document.createElement("div");
  menu.id = listboxId;
  menu.className = "cselect-menu";
  menu.setAttribute("role", "listbox");

  wrap.appendChild(trigger);
  wrap.appendChild(menu);
  sel.insertAdjacentElement("afterend", wrap);
  enhancedSelects.set(sel, wrap);

  let activeIdx = -1;
  let typeBuf = "";
  let typeTimer = null;

  const openMenu = () => {
    closeAllSelects(wrap);
    const rect = trigger.getBoundingClientRect();
    const spaceBelow = window.innerHeight - rect.bottom;
    const shouldFlip =
      wrap.dataset.for === "top-preset-select" ||
      (spaceBelow < 310 && rect.top > spaceBelow);
    wrap.classList.toggle("drop-up", shouldFlip);
    wrap.classList.add("open");
    trigger.setAttribute("aria-expanded", "true");
    activeIdx = setActiveIndex(wrap, Math.max(0, sel.selectedIndex));
  };

  const toggleOpen = () => {
    if (sel.disabled) return;
    if (wrap.classList.contains("open")) {
      closeAllSelects();
    } else {
      openMenu();
    }
  };

  const commitIndex = (idx) => {
    const opts = Array.from(sel.options);
    if (!opts[idx]) return;
    const changed = sel.value !== opts[idx].value;
    sel.value = opts[idx].value;
    closeAllSelects();
    refreshSelect(sel);
    if (changed) {
      sel.dispatchEvent(new Event("change", { bubbles: true }));
    }
    trigger.focus();
  };

  trigger.addEventListener("click", (e) => {
    e.stopPropagation();
    toggleOpen();
  });

  trigger.addEventListener("keydown", (e) => {
    if (sel.disabled) return;
    const opts = Array.from(sel.options);
    if (!opts.length) return;
    const isOpen = wrap.classList.contains("open");

    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      const delta = e.key === "ArrowDown" ? 1 : -1;
      if (!isOpen) {
        const nextIdx = Math.max(0, Math.min(opts.length - 1, sel.selectedIndex + delta));
        if (nextIdx !== sel.selectedIndex) {
          sel.selectedIndex = nextIdx;
          refreshSelect(sel);
          sel.dispatchEvent(new Event("change", { bubbles: true }));
        }
      } else {
        activeIdx = setActiveIndex(wrap, activeIdx + delta);
      }
    } else if (e.key === "Home") {
      e.preventDefault();
      if (!isOpen) openMenu();
      activeIdx = setActiveIndex(wrap, 0);
    } else if (e.key === "End") {
      e.preventDefault();
      if (!isOpen) openMenu();
      activeIdx = setActiveIndex(wrap, opts.length - 1);
    } else if (e.key === "Enter" || e.key === " ") {
      e.preventDefault();
      if (isOpen && activeIdx >= 0) {
        commitIndex(activeIdx);
      } else {
        openMenu();
      }
    } else if (e.key === "Escape") {
      if (isOpen) {
        e.preventDefault();
        closeAllSelects();
        trigger.focus();
      }
    } else if (e.key.length === 1 && !e.ctrlKey && !e.altKey && !e.metaKey) {
      typeBuf = (typeBuf + e.key).toLowerCase();
      clearTimeout(typeTimer);
      typeTimer = setTimeout(() => { typeBuf = ""; }, 600);
      const matchIdx = opts.findIndex((o) => (o.textContent || "").trim().toLowerCase().startsWith(typeBuf));
      if (matchIdx >= 0) {
        if (isOpen) {
          activeIdx = setActiveIndex(wrap, matchIdx);
        } else {
          sel.selectedIndex = matchIdx;
          refreshSelect(sel);
          sel.dispatchEvent(new Event("change", { bubbles: true }));
        }
      }
    }
  });

  if (!selectGlobalsBound) {
    selectGlobalsBound = true;
    document.addEventListener("click", (e) => {
      const targetWrap = e.target.closest?.(".cselect");
      if (!targetWrap) closeAllSelects();
    });
    document.addEventListener("keydown", (e) => {
      if (e.key === "Escape") closeAllSelects();
    });
    window.addEventListener("blur", () => closeAllSelects());
  }

  refreshSelect(sel);
}

export function refreshSelect(sel) {
  const wrap = enhancedSelects.get(sel);
  if (!wrap) return;
  const uid = sel.id || wrap.dataset.for || "cs";
  const trigger = wrap.querySelector(".cselect-trigger");
  const labelEl = wrap.querySelector(".cselect-label");
  const metaEl = wrap.querySelector(".cselect-trigger-meta");
  const menu = wrap.querySelector(".cselect-menu");

  wrap.classList.toggle("hidden", sel.classList.contains("hidden"));
  wrap.classList.toggle("disabled", Boolean(sel.disabled));
  trigger.disabled = Boolean(sel.disabled);

  const selectedOpt = sel.options[sel.selectedIndex] || sel.options[0] || null;
  labelEl.textContent = selectedOpt ? selectedOpt.textContent : "";

  const badgeText = selectedOpt?.dataset?.badge || "";
  const existingBadge = metaEl.querySelector(".cselect-badge");
  if (badgeText) {
    if (existingBadge) {
      existingBadge.textContent = badgeText;
    } else {
      const b = document.createElement("span");
      b.className = "cselect-badge";
      b.textContent = badgeText;
      metaEl.insertBefore(b, metaEl.firstChild);
    }
  } else if (existingBadge) {
    existingBadge.remove();
  }

  const opts = Array.from(sel.options);
  const existingBtns = Array.from(menu.querySelectorAll(".cselect-option"));
  const canReuse =
    existingBtns.length === opts.length &&
    opts.every((opt, i) => {
      const btn = existingBtns[i];
      return (
        btn.dataset.value === opt.value &&
        (btn.querySelector(".cselect-option-text")?.textContent || "") === opt.textContent &&
        (btn.querySelector(".cselect-badge")?.textContent || "") === (opt.dataset?.badge || "")
      );
    });

  if (canReuse) {
    opts.forEach((opt, i) => {
      const isSel = opt.value === sel.value;
      const btn = existingBtns[i];
      btn.classList.toggle("selected", isSel);
      btn.setAttribute("aria-selected", isSel ? "true" : "false");
    });
    return;
  }

  menu.innerHTML = "";
  opts.forEach((opt, i) => {
    const btn = document.createElement("button");
    btn.type = "button";
    btn.id = `copt-${uid}-${i}`;
    btn.dataset.value = opt.value;
    btn.className = `cselect-option${opt.value === sel.value ? " selected" : ""}`;
    btn.setAttribute("role", "option");
    btn.setAttribute("aria-selected", opt.value === sel.value ? "true" : "false");

    const textSpan = document.createElement("span");
    textSpan.className = "cselect-option-text";
    textSpan.textContent = opt.textContent;

    const rightSpan = document.createElement("span");
    rightSpan.className = "cselect-option-right";
    if (opt.dataset?.badge) {
      const b = document.createElement("span");
      b.className = "cselect-badge";
      b.textContent = opt.dataset.badge;
      rightSpan.appendChild(b);
    }
    rightSpan.insertAdjacentHTML("beforeend", CHECK_SVG);

    btn.appendChild(textSpan);
    btn.appendChild(rightSpan);
    btn.onclick = (e) => {
      e.stopPropagation();
      const changed = sel.value !== opt.value;
      sel.value = opt.value;
      closeAllSelects();
      refreshSelect(sel);
      if (changed) {
        sel.dispatchEvent(new Event("change", { bubbles: true }));
      }
      trigger.focus();
    };
    menu.appendChild(btn);
  });
}

export function enhanceAllSelects() {
  document.querySelectorAll("select").forEach(enhanceSelect);
}

export function refreshAllSelects() {
  enhancedSelects.forEach((_, sel) => refreshSelect(sel));
}
