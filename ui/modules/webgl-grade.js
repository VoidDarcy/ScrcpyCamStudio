import { store, LUT_PRESET_INDEX, DEFAULT_COLOR_GRADE } from "./state.js";
import { isGradeActive } from "./grade-math.js";
import { $ } from "./ipc.js";

const HIST_BINS = 48;
const moduleRBins = new Uint32Array(HIST_BINS);
const moduleGBins = new Uint32Array(HIST_BINS);
const moduleBBins = new Uint32Array(HIST_BINS);
let moduleHistOffscreen = null;
let moduleHistOffscreenCtx = null;
let moduleLastHistMs = 0;

function getFrameSourceDims(source) {
  if (!source) return { w: 0, h: 0 };
  return {
    w: source.displayWidth || source.videoWidth || source.naturalWidth || source.width || source.codedWidth || 0,
    h: source.displayHeight || source.videoHeight || source.naturalHeight || source.height || source.codedHeight || 0,
  };
}

export function createWebGLGradeRenderer(canvas) {
  if (!canvas) return null;
  // Audited all readbacks across ui/: drawGradeHistogram and media.js executeCapturePhoto
  // both read synchronously in the same JS turn immediately after renderer.render().
  const gl = canvas.getContext("webgl2", {
    alpha: false,
    antialias: false,
    preserveDrawingBuffer: false,
    premultipliedAlpha: false,
  });
  if (!gl) return null;

  const vsSrc = `#version 300 es
    in vec2 a_pos;
    out vec2 v_uv;
    void main() {
      v_uv = a_pos * 0.5 + 0.5;
      gl_Position = vec4(a_pos, 0.0, 1.0);
    }
  `;

  const fsSrc = `#version 300 es
    precision highp float;
    precision highp sampler3D;
    in vec2 v_uv;
    out vec4 fragColor;

    uniform sampler2D u_tex;
    uniform sampler3D u_customLut;
    uniform int u_hasCustomLut;
    uniform int u_bypass;
    uniform int u_zebras;
    uniform int u_splitEnabled;
    uniform float u_splitX;
    uniform int u_lutPreset;
    uniform float u_lutIntensity;

    uniform float u_exposure;
    uniform float u_contrast;
    uniform float u_highlights;
    uniform float u_shadows;
    uniform float u_temperature;
    uniform float u_tint;
    uniform float u_saturation;
    uniform float u_vibrance;
    uniform vec3 u_lift;
    uniform vec3 u_gamma;
    uniform vec3 u_gain;

    vec3 applyBal(vec3 c, vec3 lift, vec3 gamma, vec3 gain) {
      vec3 li = clamp(lift, -0.3, 0.3);
      vec3 ga = clamp(gamma, -0.3, 0.3);
      vec3 gn = clamp(gain, -0.3, 0.3);
      vec3 lifted = c + li * (1.0 - clamp(c, 0.0, 1.0));
      vec3 gained = lifted * (1.0 + gn);
      return pow(max(gained, 0.0), 1.0 / max(1.0 + ga, 0.25));
    }

    vec3 applyPresetLook(vec3 rgb, int preset) {
      float r = rgb.r;
      float g = rgb.g;
      float b = rgb.b;
      if (preset == 1) { // studio-clean
        r = ((r - 0.5) * 1.07 + 0.5) * 1.015;
        g = (g - 0.5) * 1.07 + 0.5;
        b = ((b - 0.5) * 1.07 + 0.5) * 0.99;
        float l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        return vec3(l) + (vec3(r, g, b) - vec3(l)) * 1.08;
      } else if (preset == 2) { // warm-film
        r = 0.03 + r * 0.955;
        g = 0.015 + g * 0.955;
        b = 0.025 + b * 0.91;
        float l = clamp(0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0, 1.0);
        r += 0.055 * l;
        g += 0.022 * l;
        b -= 0.035 * l;
        return (vec3(r, g, b) - 0.5) * 1.06 + 0.5;
      } else if (preset == 3) { // teal-orange
        float l = clamp(0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0, 1.0);
        float sh = pow(max(1.0 - l, 0.0), 1.6);
        float hi = pow(max(l, 0.0), 1.4);
        r += hi * 0.085 - sh * 0.055;
        g += hi * 0.015 + sh * 0.022;
        b += sh * 0.085 - hi * 0.075;
        return (vec3(r, g, b) - 0.5) * 1.12 + 0.5;
      } else if (preset == 4) { // moody-oled
        r = pow(max(r, 0.0), 1.18) * 0.97;
        g = pow(max(g, 0.0), 1.16) * 0.98;
        b = pow(max(b, 0.0), 1.14) * 1.02;
        float l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        vec3 d = vec3(l) + (vec3(r, g, b) - vec3(l)) * 0.84;
        return (d - 0.5) * 1.15 + 0.5;
      } else if (preset == 5) { // crisp-daylight
        vec3 c = (vec3(r, g, b) - 0.5) * 1.12 + vec3(0.51, 0.51, 0.525);
        float l = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        return vec3(l) + (c - vec3(l)) * 1.16;
      } else if (preset == 6) { // bw-silver
        float l = clamp(0.299 * r + 0.587 * g + 0.114 * b, 0.0, 1.0);
        float s = (l - 0.5) * 1.24 + 0.5;
        return vec3(s);
      } else if (preset == 7 && u_hasCustomLut == 1) {
        vec3 coord = (clamp(rgb, 0.0, 1.0) * 32.0 + 0.5) / 33.0;
        return texture(u_customLut, coord).rgb;
      }
      return rgb;
    }

    void main() {
      vec4 src = texture(u_tex, v_uv);
      bool showRaw = (u_bypass == 1) || (u_splitEnabled == 1 && v_uv.x < u_splitX);
      if (showRaw) {
        fragColor = vec4(src.rgb, 1.0);
        return;
      }

      vec3 c = src.rgb;
      c *= exp2(clamp(u_exposure, -2.0, 2.0));

      float temp = clamp(u_temperature, -1.0, 1.0);
      float tint = clamp(u_tint, -1.0, 1.0);
      c.r *= 1.0 + temp * 0.22 + tint * 0.08;
      c.g *= 1.0 - tint * 0.14;
      c.b *= 1.0 - temp * 0.22 + tint * 0.08;

      c = applyBal(c, u_lift, u_gamma, u_gain);

      float luma = clamp(0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b, 0.0, 1.0);
      float shMask = pow(max(1.0 - luma, 0.0), 2.2);
      float hiMask = pow(max(luma, 0.0), 2.2);
      float sh = clamp(u_shadows, -1.0, 1.0);
      float hi = clamp(u_highlights, -1.0, 1.0);
      c = c + c * (sh * 0.65 * shMask) + vec3(sh * 0.08 * shMask);
      c = c + vec3((hi * 0.45 * hiMask) * (1.0 - 0.35 * hiMask));

      float conMult = 1.0 + clamp(u_contrast, -1.0, 1.0) * 0.85;
      c = (c - 0.5) * conMult + 0.5;

      float luma2 = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
      float maxC = max(c.r, max(c.g, c.b));
      float minC = min(c.r, min(c.g, c.b));
      float satLvl = clamp(maxC - minC, 0.0, 1.0);
      float factor = max(0.0, 1.0 + clamp(u_saturation, -1.0, 1.0) + clamp(u_vibrance, -1.0, 1.0) * (1.0 - satLvl) * 0.85);
      c = vec3(luma2) + (c - vec3(luma2)) * factor;

      float intensity = clamp(u_lutIntensity, 0.0, 1.0);
      if (intensity > 0.001 && u_lutPreset > 0) {
        vec3 baseC = clamp(c, 0.0, 1.0);
        vec3 lutC = applyPresetLook(baseC, u_lutPreset);
        c = mix(baseC, lutC, intensity);
      }

      vec3 outRgb = clamp(c, 0.0, 1.0);
      if (u_zebras == 1) {
        float yl = dot(outRgb, vec3(0.2126, 0.7152, 0.0722));
        if (yl > 0.94 && mod(gl_FragCoord.x + gl_FragCoord.y, 12.0) < 5.0) {
          outRgb = mix(outRgb, vec3(1.0, 0.35, 0.22), 0.78);
        }
      }
      fragColor = vec4(outRgb, 1.0);
    }
  `;

  const compile = (type, src) => {
    const sh = gl.createShader(type);
    gl.shaderSource(sh, src);
    gl.compileShader(sh);
    if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
      gl.deleteShader(sh);
      return null;
    }
    return sh;
  };
  const vs = compile(gl.VERTEX_SHADER, vsSrc);
  const fs = compile(gl.FRAGMENT_SHADER, fsSrc);
  if (!vs || !fs) {
    if (vs) gl.deleteShader(vs);
    if (fs) gl.deleteShader(fs);
    return null;
  }
  const prog = gl.createProgram();
  gl.attachShader(prog, vs);
  gl.attachShader(prog, fs);
  gl.linkProgram(prog);
  gl.deleteShader(vs);
  gl.deleteShader(fs);
  if (!gl.getProgramParameter(prog, gl.LINK_STATUS)) {
    gl.deleteProgram(prog);
    return null;
  }
  gl.useProgram(prog);

  const buf = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, buf);
  gl.bufferData(gl.ARRAY_BUFFER, new Float32Array([-1, -1, 1, -1, -1, 1, 1, 1]), gl.STATIC_DRAW);
  const aPos = gl.getAttribLocation(prog, "a_pos");
  gl.enableVertexAttribArray(aPos);
  gl.vertexAttribPointer(aPos, 2, gl.FLOAT, false, 0, 0);

  const frameTex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE0);
  gl.bindTexture(gl.TEXTURE_2D, frameTex);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);

  const lutTex = gl.createTexture();
  gl.activeTexture(gl.TEXTURE1);
  gl.bindTexture(gl.TEXTURE_3D, lutTex);
  gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_MIN_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_MAG_FILTER, gl.LINEAR);
  gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
  gl.texParameteri(gl.TEXTURE_3D, gl.TEXTURE_WRAP_R, gl.CLAMP_TO_EDGE);
  gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
  gl.texImage3D(gl.TEXTURE_3D, 0, gl.RGB8, 33, 33, 33, 0, gl.RGB, gl.UNSIGNED_BYTE, null);

  let hasCustomLut = false;
  let texW = 0;
  let texH = 0;
  let disposed = false;
  const onContextLost = (ev) => {
    ev.preventDefault();
    disposed = true;
    texW = 0;
    texH = 0;
  };
  canvas.addEventListener("webglcontextlost", onContextLost);
  const loc = (n) => gl.getUniformLocation(prog, n);
  const u = {
    tex: loc("u_tex"),
    customLut: loc("u_customLut"),
    hasCustomLut: loc("u_hasCustomLut"),
    bypass: loc("u_bypass"),
    zebras: loc("u_zebras"),
    splitEnabled: loc("u_splitEnabled"),
    splitX: loc("u_splitX"),
    lutPreset: loc("u_lutPreset"),
    lutIntensity: loc("u_lutIntensity"),
    exposure: loc("u_exposure"),
    contrast: loc("u_contrast"),
    highlights: loc("u_highlights"),
    shadows: loc("u_shadows"),
    temperature: loc("u_temperature"),
    tint: loc("u_tint"),
    saturation: loc("u_saturation"),
    vibrance: loc("u_vibrance"),
    lift: loc("u_lift"),
    gamma: loc("u_gamma"),
    gain: loc("u_gain"),
  };
  gl.uniform1i(u.tex, 0);
  gl.uniform1i(u.customLut, 1);

  return {
    isDisposed() {
      return disposed || gl.isContextLost();
    },
    setCustomLut(rgb33) {
      if (disposed || gl.isContextLost()) return;
      if (!rgb33 || rgb33.length !== 33 * 33 * 33 * 3) {
        hasCustomLut = false;
        return;
      }
      gl.activeTexture(gl.TEXTURE1);
      gl.bindTexture(gl.TEXTURE_3D, lutTex);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 1);
      gl.texSubImage3D(gl.TEXTURE_3D, 0, 0, 0, 0, 33, 33, 33, gl.RGB, gl.UNSIGNED_BYTE, rgb33);
      hasCustomLut = true;
    },
    uploadFrame(source) {
      if (disposed || gl.isContextLost() || !source) return;
      const { w, h } = getFrameSourceDims(source);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, frameTex);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
      if (w > 0 && h > 0 && texW === w && texH === h) {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, gl.RGBA, gl.UNSIGNED_BYTE, source);
      } else {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
        texW = w;
        texH = h;
      }
    },
    uploadRgbaPixels(width, height, rgbaBytes) {
      if (disposed || gl.isContextLost() || !rgbaBytes || width <= 0 || height <= 0) return;
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, frameTex);
      gl.pixelStorei(gl.UNPACK_FLIP_Y_WEBGL, true);
      gl.pixelStorei(gl.UNPACK_ALIGNMENT, 4);
      if (texW === width && texH === height) {
        gl.texSubImage2D(gl.TEXTURE_2D, 0, 0, 0, width, height, gl.RGBA, gl.UNSIGNED_BYTE, rgbaBytes);
      } else {
        gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, width, height, 0, gl.RGBA, gl.UNSIGNED_BYTE, rgbaBytes);
        texW = width;
        texH = height;
      }
    },
    render(grade, opts = {}) {
      if (disposed || gl.isContextLost()) return;
      const g = grade || DEFAULT_COLOR_GRADE;
      gl.viewport(0, 0, canvas.width, canvas.height);
      gl.useProgram(prog);
      gl.uniform1i(u.hasCustomLut, hasCustomLut ? 1 : 0);
      gl.uniform1i(u.bypass, opts.forceRaw || !g.pro_mode_enabled || g.bypass ? 1 : 0);
      gl.uniform1i(u.zebras, opts.zebras ? 1 : 0);
      gl.uniform1i(u.splitEnabled, opts.splitEnabled && g.pro_mode_enabled && !g.bypass ? 1 : 0);
      gl.uniform1f(u.splitX, Math.max(0.05, Math.min(0.95, opts.splitX ?? 0.5)));
      const presetIdx = LUT_PRESET_INDEX[(g.lut_preset || "none").toLowerCase()] || 0;
      gl.uniform1i(u.lutPreset, presetIdx);
      gl.uniform1f(u.lutIntensity, Number(g.lut_intensity ?? 1.0));
      gl.uniform1f(u.exposure, Number(g.exposure) || 0);
      gl.uniform1f(u.contrast, Number(g.contrast) || 0);
      gl.uniform1f(u.highlights, Number(g.highlights) || 0);
      gl.uniform1f(u.shadows, Number(g.shadows) || 0);
      gl.uniform1f(u.temperature, Number(g.temperature) || 0);
      gl.uniform1f(u.tint, Number(g.tint) || 0);
      gl.uniform1f(u.saturation, Number(g.saturation) || 0);
      gl.uniform1f(u.vibrance, Number(g.vibrance) || 0);
      gl.uniform3f(u.lift, Number(g.lift_r) || 0, Number(g.lift_g) || 0, Number(g.lift_b) || 0);
      gl.uniform3f(u.gamma, Number(g.gamma_r) || 0, Number(g.gamma_g) || 0, Number(g.gamma_b) || 0);
      gl.uniform3f(u.gain, Number(g.gain_r) || 0, Number(g.gain_g) || 0, Number(g.gain_b) || 0);
      gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      texW = 0;
      texH = 0;
      canvas.removeEventListener("webglcontextlost", onContextLost);
      try {
        gl.bindTexture(gl.TEXTURE_2D, null);
        gl.bindTexture(gl.TEXTURE_3D, null);
        gl.bindBuffer(gl.ARRAY_BUFFER, null);
        gl.useProgram(null);
        gl.deleteTexture(frameTex);
        gl.deleteTexture(lutTex);
        gl.deleteBuffer(buf);
        gl.deleteProgram(prog);
      } catch (_) {}
    },
  };
}


export function drawGradeHistogram(sourceCanvas) {
  const histCanvas = $("grade-histogram-canvas");
  if (!histCanvas || !sourceCanvas || !store.proGradeOpen) return;
  const now = performance.now();
  if (now - moduleLastHistMs < 120) return;
  moduleLastHistMs = now;
  if (!moduleHistOffscreen) {
    moduleHistOffscreen = document.createElement("canvas");
    moduleHistOffscreen.width = 64;
    moduleHistOffscreen.height = 36;
    moduleHistOffscreenCtx = moduleHistOffscreen.getContext("2d", { willReadFrequently: true });
  }
  const octx = moduleHistOffscreenCtx;
  const hctx = histCanvas.getContext("2d");
  if (!octx || !hctx) return;
  octx.clearRect(0, 0, 64, 36);
  octx.drawImage(sourceCanvas, 0, 0, 64, 36);
  const data = octx.getImageData(0, 0, 64, 36).data;
  moduleRBins.fill(0);
  moduleGBins.fill(0);
  moduleBBins.fill(0);
  for (let i = 0; i < data.length; i += 4) {
    moduleRBins[Math.min(HIST_BINS - 1, (data[i] * HIST_BINS) >> 8)]++;
    moduleGBins[Math.min(HIST_BINS - 1, (data[i + 1] * HIST_BINS) >> 8)]++;
    moduleBBins[Math.min(HIST_BINS - 1, (data[i + 2] * HIST_BINS) >> 8)]++;
  }
  let maxVal = 1;
  for (let i = 0; i < HIST_BINS; i++) {
    if (moduleRBins[i] > maxVal) maxVal = moduleRBins[i];
    if (moduleGBins[i] > maxVal) maxVal = moduleGBins[i];
    if (moduleBBins[i] > maxVal) maxVal = moduleBBins[i];
  }
  const W = histCanvas.width;
  const H = histCanvas.height;
  hctx.clearRect(0, 0, W, H);
  hctx.globalCompositeOperation = "screen";
  const drawCh = (arr, color) => {
    hctx.beginPath();
    hctx.moveTo(0, H);
    for (let i = 0; i < HIST_BINS; i++) {
      const x = (i / (HIST_BINS - 1)) * W;
      const y = H - (Math.min(1, Math.sqrt(arr[i] / maxVal))) * (H - 3);
      hctx.lineTo(x, y);
    }
    hctx.lineTo(W, H);
    hctx.closePath();
    hctx.fillStyle = color;
    hctx.fill();
  };
  drawCh(moduleRBins, "rgba(255, 92, 92, 0.55)");
  drawCh(moduleGBins, "rgba(92, 224, 132, 0.55)");
  drawCh(moduleBBins, "rgba(92, 168, 255, 0.55)");
  hctx.globalCompositeOperation = "source-over";
}

