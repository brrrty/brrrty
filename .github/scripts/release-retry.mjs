#!/usr/bin/env node
// Decides what .github/workflows/release-retry.yml does with a release run
// that has finished. GitHub often hands out no macOS runner: after 15 minutes
// in the queue the job is cancelled, and everything that needs it is skipped.
//
//   CONCLUSION=failure ATTEMPT=1 node release-retry.mjs < jobs
//
// CONCLUSION and ATTEMPT are the run's, and stdin holds that attempt's jobs,
// one JSON object a line: {"conclusion": "...", "steps": <count>, "labels": [...]}.
// Prints `rerun`, `give-up` or `leave`.

import fs from 'node:fs';
import { fileURLToPath } from 'node:url';

// Every attempt counts, the first one and any rerun by hand too.
const ATTEMPTS = 6;

const neverStartedOnMac = (job) =>
  job.conclusion === 'cancelled' && job.steps === 0 && job.labels.some((label) => label.startsWith('macos-'));

export function decide({ conclusion, attempt, jobs }) {
  if (conclusion !== 'failure') return 'leave';
  const unfinished = jobs.filter((job) => !['success', 'skipped'].includes(job.conclusion));
  // Anything else that went wrong would only go wrong again, or needs a look.
  if (unfinished.length === 0 || !unfinished.every(neverStartedOnMac)) return 'leave';
  return attempt < ATTEMPTS ? 'rerun' : 'give-up';
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const jobs = fs
    .readFileSync(0, 'utf8')
    .split('\n')
    .filter(Boolean)
    .map((line) => JSON.parse(line));
  console.log(decide({ conclusion: process.env.CONCLUSION, attempt: Number(process.env.ATTEMPT), jobs }));
}
