export function isGradeNeutral(g) {
  if (!g) return true;
  const eps = 0.001;
  const hasPreset =
    g.lut_preset && g.lut_preset !== "none" && Math.abs(Number(g.lut_intensity) || 0) > eps;
  if (hasPreset && g.lut_preset !== "custom") return false;
  if (hasPreset && g.lut_preset === "custom" && (g.custom_lut_path || "").trim()) return false;
  const keys = [
    "exposure", "contrast", "highlights", "shadows",
    "temperature", "tint", "saturation", "vibrance",
    "lift_r", "lift_g", "lift_b",
    "gamma_r", "gamma_g", "gamma_b",
    "gain_r", "gain_g", "gain_b",
  ];
  return keys.every((k) => Math.abs(Number(g[k]) || 0) <= eps);
}

export function isGradeActive(g) {
  return Boolean(g && g.pro_mode_enabled && !g.bypass && !isGradeNeutral(g));
}

export function base64ToUint8(b64) {
  const bin = atob(b64);
  const arr = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) arr[i] = bin.charCodeAt(i);
  return arr;
}

export function sampleCustomLut33Js(rgb, lutRgb33 = null) {
  if (!lutRgb33 || lutRgb33.length !== 33 * 33 * 33 * 3) return rgb;
  const clamp01 = (v) => Math.max(0, Math.min(1, v));
  const rx = clamp01(rgb[0]) * 32;
  const gy = clamp01(rgb[1]) * 32;
  const bz = clamp01(rgb[2]) * 32;
  const r0 = Math.min(32, Math.floor(rx));
  const g0 = Math.min(32, Math.floor(gy));
  const b0 = Math.min(32, Math.floor(bz));
  const r1 = Math.min(32, r0 + 1);
  const g1 = Math.min(32, g0 + 1);
  const b1 = Math.min(32, b0 + 1);
  const fr = rx - r0;
  const fg = gy - g0;
  const fb = bz - b0;
  const at = (r, g, b) => {
    const idx = ((b * 33 + g) * 33 + r) * 3;
    return [
      lutRgb33[idx] / 255,
      lutRgb33[idx + 1] / 255,
      lutRgb33[idx + 2] / 255,
    ];
  };
  const mix = (a, b, t) => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];
  const c00 = mix(at(r0, g0, b0), at(r1, g0, b0), fr);
  const c10 = mix(at(r0, g1, b0), at(r1, g1, b0), fr);
  const c01 = mix(at(r0, g0, b1), at(r1, g0, b1), fr);
  const c11 = mix(at(r0, g1, b1), at(r1, g1, b1), fr);
  return mix(mix(c00, c10, fg), mix(c01, c11, fg), fb);
}

export function evaluateGradeRgbJs(rgb, g, lutRgb33 = null) {
  const cl = (v, lo, hi) => Math.max(lo, Math.min(hi, v));
  const expMult = Math.pow(2, cl(Number(g.exposure) || 0, -2, 2));
  let r = rgb[0] * expMult;
  let gr = rgb[1] * expMult;
  let b = rgb[2] * expMult;

  const temp = cl(Number(g.temperature) || 0, -1, 1);
  const tint = cl(Number(g.tint) || 0, -1, 1);
  r *= 1 + temp * 0.22 + tint * 0.08;
  gr *= 1 - tint * 0.14;
  b *= 1 - temp * 0.22 + tint * 0.08;

  const bal = (c, li, ga, gn) => {
    const lifted = c + cl(li, -0.3, 0.3) * (1 - cl(c, 0, 1));
    const gained = lifted * (1 + cl(gn, -0.3, 0.3));
    return Math.pow(Math.max(0, gained), 1 / Math.max(0.25, 1 + cl(ga, -0.3, 0.3)));
  };
  r = bal(r, Number(g.lift_r) || 0, Number(g.gamma_r) || 0, Number(g.gain_r) || 0);
  gr = bal(gr, Number(g.lift_g) || 0, Number(g.gamma_g) || 0, Number(g.gain_g) || 0);
  b = bal(b, Number(g.lift_b) || 0, Number(g.gamma_b) || 0, Number(g.gain_b) || 0);

  const luma = cl(0.2126 * r + 0.7152 * gr + 0.0722 * b, 0, 1);
  const shM = Math.pow(1 - luma, 2.2);
  const hiM = Math.pow(luma, 2.2);
  const sh = cl(Number(g.shadows) || 0, -1, 1);
  const hi = cl(Number(g.highlights) || 0, -1, 1);
  const tone = (c) => c + c * (sh * 0.65 * shM) + sh * 0.08 * shM + hi * 0.45 * hiM * (1 - 0.35 * hiM);
  r = tone(r);
  gr = tone(gr);
  b = tone(b);

  const conMult = 1 + cl(Number(g.contrast) || 0, -1, 1) * 0.85;
  r = (r - 0.5) * conMult + 0.5;
  gr = (gr - 0.5) * conMult + 0.5;
  b = (b - 0.5) * conMult + 0.5;

  const l2 = 0.2126 * r + 0.7152 * gr + 0.0722 * b;
  const satLvl = cl(Math.max(r, gr, b) - Math.min(r, gr, b), 0, 1);
  const factor = Math.max(0, 1 + cl(Number(g.saturation) || 0, -1, 1) + cl(Number(g.vibrance) || 0, -1, 1) * (1 - satLvl) * 0.85);
  r = l2 + (r - l2) * factor;
  gr = l2 + (gr - l2) * factor;
  b = l2 + (b - l2) * factor;

  const intensity = cl(Number(g.lut_intensity ?? 1), 0, 1);
  const preset = (g.lut_preset || "none").toLowerCase();
  if (intensity > 0.001 && preset !== "none") {
    const base = [cl(r, 0, 1), cl(gr, 0, 1), cl(b, 0, 1)];
    let lr = base[0];
    let lg = base[1];
    let lb = base[2];
    if (preset === "studio-clean") {
      lr = ((lr - 0.5) * 1.07 + 0.5) * 1.015;
      lg = (lg - 0.5) * 1.07 + 0.5;
      lb = ((lb - 0.5) * 1.07 + 0.5) * 0.99;
      const l = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
      lr = l + (lr - l) * 1.08; lg = l + (lg - l) * 1.08; lb = l + (lb - l) * 1.08;
    } else if (preset === "warm-film") {
      lr = 0.03 + lr * 0.955; lg = 0.015 + lg * 0.955; lb = 0.025 + lb * 0.91;
      const l = cl(0.2126 * lr + 0.7152 * lg + 0.0722 * lb, 0, 1);
      lr = (lr + 0.055 * l - 0.5) * 1.06 + 0.5;
      lg = (lg + 0.022 * l - 0.5) * 1.06 + 0.5;
      lb = (lb - 0.035 * l - 0.5) * 1.06 + 0.5;
    } else if (preset === "teal-orange") {
      const l = cl(0.2126 * lr + 0.7152 * lg + 0.0722 * lb, 0, 1);
      const sm = Math.pow(1 - l, 1.6);
      const hm = Math.pow(l, 1.4);
      lr = (lr + hm * 0.085 - sm * 0.055 - 0.5) * 1.12 + 0.5;
      lg = (lg + hm * 0.015 + sm * 0.022 - 0.5) * 1.12 + 0.5;
      lb = (lb + sm * 0.085 - hm * 0.075 - 0.5) * 1.12 + 0.5;
    } else if (preset === "moody-oled") {
      lr = Math.pow(Math.max(0, lr), 1.18) * 0.97;
      lg = Math.pow(Math.max(0, lg), 1.16) * 0.98;
      lb = Math.pow(Math.max(0, lb), 1.14) * 1.02;
      const l = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
      lr = (l + (lr - l) * 0.84 - 0.5) * 1.15 + 0.5;
      lg = (l + (lg - l) * 0.84 - 0.5) * 1.15 + 0.5;
      lb = (l + (lb - l) * 0.84 - 0.5) * 1.15 + 0.5;
    } else if (preset === "crisp-daylight") {
      lr = (lr - 0.5) * 1.12 + 0.51; lg = (lg - 0.5) * 1.12 + 0.51; lb = (lb - 0.5) * 1.12 + 0.525;
      const l = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
      lr = l + (lr - l) * 1.16; lg = l + (lg - l) * 1.16; lb = l + (lb - l) * 1.16;
    } else if (preset === "bw-silver") {
      const l = cl(0.299 * lr + 0.587 * lg + 0.114 * lb, 0, 1);
      const s = (l - 0.5) * 1.24 + 0.5;
      lr = s; lg = s; lb = s;
    } else if (preset === "custom" && lutRgb33) {
      [lr, lg, lb] = sampleCustomLut33Js(base, lutRgb33);
    }
    r = base[0] + (lr - base[0]) * intensity;
    gr = base[1] + (lg - base[1]) * intensity;
    b = base[2] + (lb - base[2]) * intensity;
  }
  return [cl(r, 0, 1), cl(gr, 0, 1), cl(b, 0, 1)];
}

