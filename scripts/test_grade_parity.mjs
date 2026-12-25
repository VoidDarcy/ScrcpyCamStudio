#!/usr/bin/env node
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const repoRoot = process.cwd();
const goldenPath = path.join(repoRoot, "tests", "grade_golden.json");
const gradeModulePath = path.join(repoRoot, "ui", "modules", "grade-math.js");
const { evaluateGradeRgbJs } = await import(pathToFileURL(gradeModulePath).href);

const cases = JSON.parse(fs.readFileSync(goldenPath, "utf8"));
const tol = 1.0 / 255.0;
let checked = 0;
let maxDelta = 0;

for (const c of cases) {
  for (const [input, expected] of c.samples) {
    const got = evaluateGradeRgbJs(input, c.settings, null);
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
  `PASS grade parity (${path.relative(repoRoot, gradeModulePath)}): ${checked} samples across ${cases.length} cases, maxDelta=${maxDelta.toExponential(3)}`
);
