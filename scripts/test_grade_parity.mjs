#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import vm from "node:vm";

const repoRoot = process.cwd();
const goldenPath = path.join(repoRoot, "tests", "grade_golden.json");
const gradeModulePath = path.join(repoRoot, "ui", "modules", "grade-math.js");
const appJsPath = path.join(repoRoot, "ui", "app.js");

function loadEvaluateGradeRgbJs() {
  const sourcePath = fs.existsSync(gradeModulePath) ? gradeModulePath : appJsPath;
  const source = fs.readFileSync(sourcePath, "utf8");
  const start = source.indexOf("function evaluateGradeRgbJs(rgb, g)");
  if (start === -1) {
    throw new Error(`Could not locate evaluateGradeRgbJs in ${sourcePath}`);
  }
  const openBrace = source.indexOf("{", start);
  let depth = 0;
  let end = -1;
  for (let i = openBrace; i < source.length; i += 1) {
    if (source[i] === "{") depth += 1;
    else if (source[i] === "}") {
      depth -= 1;
      if (depth === 0) {
        end = i + 1;
        break;
      }
    }
  }
  if (end === -1) {
    throw new Error("Unbalanced braces in evaluateGradeRgbJs");
  }
  const fnSrc = source.slice(start, end);
  const ctx = {
    gradeCustomLutRgb33: null,
    sampleCustomLut33Js: (rgb) => rgb,
  };
  vm.createContext(ctx);
  vm.runInContext(`${fnSrc}\nthis.evaluateGradeRgbJs = evaluateGradeRgbJs;`, ctx);
  return { fn: ctx.evaluateGradeRgbJs, sourcePath };
}

const cases = JSON.parse(fs.readFileSync(goldenPath, "utf8"));
const { fn: evaluateGradeRgbJs, sourcePath } = loadEvaluateGradeRgbJs();
const tol = 1.0 / 255.0;
let checked = 0;
let maxDelta = 0;

for (const c of cases) {
  for (const [input, expected] of c.samples) {
    const got = evaluateGradeRgbJs(input, c.settings);
    for (let ch = 0; ch < 3; ch += 1) {
      const delta = Math.abs(got[ch] - expected[ch]);
      if (delta > maxDelta) maxDelta = delta;
      if (delta >= tol) {
        console.error(
          `FAIL ${c.name} input=${JSON.stringify(input)} ch=${ch}: js=${got[ch]} golden=${expected[ch]} delta=${delta}`
        );
        process.exit(1);
      }
    }
    checked += 1;
  }
}

console.log(
  `PASS grade parity (${path.relative(repoRoot, sourcePath)}): ${checked} samples across ${cases.length} cases, maxDelta=${maxDelta.toExponential(3)}`
);
