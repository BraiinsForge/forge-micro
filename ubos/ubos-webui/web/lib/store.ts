// Shared reactive dashboard state, driven by a single 2 s poll of
// /api/info and /api/system/temperature, which also reads
// /api/system/info when it is asked and /api/system/hardware while it
// lacks a value. TopNav (action state), the
// Dashboard rows and the chart buffers all read from here so there is
// one poll for the whole page.

import { createSignal } from './signal';
import { getHardware, getInfo, getSystemInfo, getTemperature } from './api';
import { SOURCES } from './types';
import type { Hardware, Info, Source, SystemInfo, Temperature } from './types';

export const SAMPLES = 150; // 150 × 2 s = 5-minute rolling window
const FAIL_THRESHOLD = 3; // consecutive misses before the link reads Dead
// Ticks that read the hardware again while it lacks the PSU model: a
// minute for the page, so a board whose supply names no model stops.
const HW_RETRIES = 30;

// A chart buffer holds one value per poll, with `null` for a missed or
// absent sample so the line breaks rather than interpolating over a gap.
type Sample = number | null;

const emptyBuf = (): Sample[] => new Array<Sample>(SAMPLES).fill(null);

export interface Dash {
  info: Info | null;
  temperature: Temperature | null;
  sys: SystemInfo | null;
  hw: Hardware | null;
  link: boolean;
  hr: Sample[];
  // The hottest reading of each kind, which the fan follows and the stop
  // judges. The board sends `null` for a kind that a sample did not read,
  // so a stale kind breaks its line.
  temp: Record<Source, Sample[]>;
  wall: Sample[];
  rail: Sample[];
}

export const dash: Dash = {
  info: null,
  temperature: null,
  sys: null,
  hw: null,
  link: false,
  hr: emptyBuf(),
  temp: { chip: emptyBuf(), hashboard: emptyBuf() },
  wall: emptyBuf(),
  rail: emptyBuf(),
};

const sig = createSignal(dash);
export const useDash = sig.useValue;

function push(buf: Sample[], value: Sample): void {
  buf.shift();
  buf.push(value);
}

let failures = 0;
let timer: ReturnType<typeof setInterval> | null = null;
let hwLeft = HW_RETRIES;
let sysWanted = true;

// Read the system info on the next tick, as the hostname can change in
// Config.
export function rereadSys(): void {
  sysWanted = true;
}

async function tick(): Promise<void> {
  try {
    // One after the other, because the REST pool is often one connection
    // deep. A failure of either one is a miss.
    const data = await getInfo();
    const temperature = await getTemperature();
    failures = 0;
    dash.link = true;
    dash.info = data;
    dash.temperature = temperature;
    push(dash.hr, data.hashrate ?? null);
    for (const kind of SOURCES) push(dash.temp[kind], temperature[`${kind}Max`]);
    push(dash.wall, data.wall_power_mw == null ? null : data.wall_power_mw / 1000);
    push(dash.rail, data.rail_power_mw == null ? null : data.rail_power_mw / 1000);
  } catch (error) {
    failures++;
    if (failures >= FAIL_THRESHOLD) dash.link = false;
    // The system info and the hardware wait for a tick the board answers.
    sig.notify();
    return;
  }
  sig.notify();
  if (sysWanted) {
    sysWanted = false;
    try {
      dash.sys = await getSystemInfo();
      sig.notify();
    } catch (_) {
      sysWanted = true; // tried again on a later tick
    }
  }
  // The board reads its hardware before the API starts, but detects the
  // PSU model at the first init of the supply, and the page reloads as
  // soon as a rebooted board answers, so a read that fails or lacks the
  // model is tried again.
  if (dash.hw == null || (dash.hw.psuModel == null && hwLeft-- > 0)) {
    try {
      dash.hw = await getHardware();
      sig.notify();
    } catch (_) {
      /* tried again on a later tick */
    }
  }
}

export function startPoll(): void {
  if (timer) return;
  tick();
  timer = setInterval(tick, 2000);
}

export function stopPoll(): void {
  if (timer) clearInterval(timer);
  timer = null;
}
