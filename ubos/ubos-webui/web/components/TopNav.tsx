import { useState } from 'preact/hooks';
import ActionMenu from './ActionMenu';
import { downloadSnapshot } from '../lib/snapshot';
import { cycleTheme } from '../lib/theme';
import type { BoardNotice } from '../app';

export interface TopNavProps {
  view: string;
  boardNotice: BoardNotice;
  /** The brand the board reports, which replaces the build-time one. */
  brand?: string | null;
}

export default function TopNav({ view, boardNotice, brand }: TopNavProps) {
  // A snapshot reads every endpoint in turn, so a second click waits for
  // the first one to end.
  const [saving, setSaving] = useState(false);
  async function saveSnapshot(): Promise<void> {
    setSaving(true);
    try {
      await downloadSnapshot();
    } finally {
      setSaving(false);
    }
  }

  return (
    <nav class="bar">
      <span class="logo">
        <img src="/dashboard-logo.svg" alt={brand || __BRAND_NAME__} />
      </span>
      <a href="#dash" class={view === 'dash' ? 'on' : ''}>
        Dashboard
      </a>
      <a href="#config" class={view === 'config' ? 'on' : ''}>
        Configuration
      </a>
      <a href="#events" class={view === 'events' ? 'on' : ''}>
        Events
      </a>
      <span class="sp"></span>

      <ActionMenu boardNotice={boardNotice} />

      <button
        type="button"
        class="navBtn snapBtn"
        aria-label="Download snapshot"
        title="Download snapshot"
        disabled={saving}
        onClick={saveSnapshot}
      >
        <svg class="navIcon" aria-hidden="true">
          <use href="#iSave" />
        </svg>
      </button>

      <button
        type="button"
        class="thm"
        onClick={cycleTheme}
        aria-label="Cycle theme: auto, light, dark"
      >
        <svg class="thmIcon iAuto" aria-hidden="true">
          <use href="#iAuto" />
        </svg>
        <svg class="thmIcon iSun" aria-hidden="true">
          <use href="#iSun" />
        </svg>
        <svg class="thmIcon iMoon" aria-hidden="true">
          <use href="#iMoon" />
        </svg>
      </button>

      <form class="lo" method="post" action="/logout">
        <button id="nLogout" class="navBtn" type="submit" aria-label="Log out" title="Log out">
          <svg class="navIcon" aria-hidden="true">
            <use href="#iLogout" />
          </svg>
        </button>
      </form>
    </nav>
  );
}
