export const TAB_ORDER = { camera: 0, obs: 1, recordings: 2, settings: 3 };
export const TAB_KEYS = ["camera", "obs", "recordings", "settings"];
export const NOTCH_KEYS = ["video", "photo"];
export const PHOTO_TIMERS = [0, 3, 5, 10];
export const MAX_MEDIA_ITEMS = 250;

export const DEFAULT_COLOR_GRADE = {
  pro_mode_enabled: false,
  bypass: false,
  lut_preset: "none",
  custom_lut_path: "",
  custom_lut_name: "",
  lut_intensity: 1.0,
  exposure: 0.0,
  contrast: 0.0,
  highlights: 0.0,
  shadows: 0.0,
  temperature: 0.0,
  tint: 0.0,
  saturation: 0.0,
  vibrance: 0.0,
  lift_r: 0.0,
  lift_g: 0.0,
  lift_b: 0.0,
  gamma_r: 0.0,
  gamma_g: 0.0,
  gamma_b: 0.0,
  gain_r: 0.0,
  gain_g: 0.0,
  gain_b: 0.0,
};

export const LUT_PRESET_LABELS = {
  none: "NEUTRAL",
  "studio-clean": "STUDIO CLEAN",
  "warm-film": "WARM FILM",
  "teal-orange": "TEAL & ORANGE",
  "moody-oled": "MOODY OLED",
  "crisp-daylight": "CRISP DAYLIGHT",
  "bw-silver": "B&W SILVER",
  custom: "CUSTOM LUT",
};

export const LUT_PRESET_INDEX = {
  none: 0,
  "studio-clean": 1,
  "warm-film": 2,
  "teal-orange": 3,
  "moody-oled": 4,
  "crisp-daylight": 5,
  "bw-silver": 6,
  custom: 7,
};

export const store = {
  boot: null,
  S: null,
  activeTab: "camera",
  selectedRecPath: null,
  selectedPhotoPath: null,
  latestPhoto: null,
  latestPhotoDataUrl: null,
  photoTimerSec: 0,
  showViewfinderGrid: false,
  countdownInterval: null,
  obsFramingTimer: null,
  obsColorTimer: null,
  obsProGradeTimer: null,
  commitSettingsTimer: null,
  framingAnimRaf: 0,
  lastProbedCameras: [],
  photoWs: null,
  photoWsUrl: "",
  photoDecoder: null,
  photoDecoderCodec: "",
  photoGotKeyFrame: false,
  photoStreamActive: false,
  photoUseSoftDecode: false,
  photoUse2dFallback: false,
  mirrorWs: null,
  mirrorWsUrl: "",
  mirrorStreamActive: false,
  lastMirrorFrame: null,
  liveTileHasVideoFrame: false,
  proGradeOpen: false,
  proGradeFloating: false,
  gradeHoldRaw: false,
  photoZebrasEnabled: false,
  lightboxCloseAnim: null,
  lightboxPhotoItem: null,
  savedLooks: [],
  latestUpdateUrl: "",
  latestUpdateInfo: null,
  isInstallingUpdate: false,
  gradeCustomLutRgb33: null,
  gradeCustomLutLoadedPath: "",
  previewGradeRenderer: null,
  photoGradeRenderer: null,
  gradeLastPhotoFrame: null,
  orbPrimaryLayer: "layers",
  layerPickerPinned: false,
  grade3dIntroActive: false,
  orbHovered: false,
  orbHolding: false,
  orbIgnoreHoverUntilLeave: false,
  allPhotosCache: [],
  allRecordingsCache: [],
};

export function ensureGradeObj() {
  if (!store.S) return { ...DEFAULT_COLOR_GRADE };
  if (!store.S.color_grade || typeof store.S.color_grade !== "object") {
    store.S.color_grade = { ...DEFAULT_COLOR_GRADE };
  } else {
    store.S.color_grade = { ...DEFAULT_COLOR_GRADE, ...store.S.color_grade };
  }
  return store.S.color_grade;
}
