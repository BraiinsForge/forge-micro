import { useEffect, useRef, useState } from 'preact/hooks';
import { ApiError, postJSON } from '../lib/api';
import { useDash } from '../lib/store';
import type { BoardNotice } from '../app';

export interface ActionMenuProps {
  boardNotice: BoardNotice;
}

export default function ActionMenu({ boardNotice }: ActionMenuProps) {
  const dash = useDash();

  const [open, setOpen] = useState(false);
  // Which action is waiting on its confirm step, if any.
  const [confirming, setConfirming] = useState<'restart' | 'thermal' | null>(null);
  const [inFlight, setInFlight] = useState(false);
  const [msg, setMsg] = useState('');
  const wrapRef = useRef<HTMLDivElement>(null); // menu wrapper, for outside-click detection

  // Start/Stop disabled states. Both buttons stay live until the info
  // endpoint answers; an OTA stop locks both.
  const stopped = dash.info?.stopped;
  const running = dash.info?.running;
  const reason = dash.info?.stop_reason;
  // While the miner waits for a pool, nothing is stopped and nothing
  // runs, so Start would start a manager that is not stopped. The
  // miner leaves that state by itself once a pool holds a job.
  const waitingForPool = dash.info?.mining_state === 'waitingForPool';
  // The last sample read neither kind, so the chip temperature stopped
  // with the board.
  const temperature = dash.temperature;
  const noReading = temperature?.chipMax == null && temperature?.hashboardMax == null;
  // See "The overheat stop" in docs/MINING.md. An
  // overheat stop does not answer to a bare start, so Start opens
  // the confirm step below and the confirm clears the stop and starts.
  const overheated = reason === 'dangerousTemperature';
  // See "The missing temperature stop" in the rustdoc of
  // ubos_mining::miner. This stop
  // does not answer to a bare start either, so Start opens the same
  // confirm step with a text of its own.
  const unreadable = reason === 'temperatureUnreadable';
  // Both temperature stops end on the thermal clear and not on a start.
  const needsClear = overheated || unreadable;
  // See "The failed chain stop" in the rustdoc of ubos_mining::miner.
  // The manager holds no
  // reason for this stop, and a bare start ends it.
  const chainFailed = reason === 'chainFailed';
  // Whether Start is inert, which depends on why mining is stopped.
  // Start answers alone only where `userRequest` or `chainFailed` is the
  // dominant reason. The two temperature reasons are the exception: they are the
  // highest reasons, so one can stand in front of a firmware update, and
  // Start stays live to open the confirm step. Every other reason
  // leaves it disabled. The severity order both tests rest on is in
  // "The overheat stop" in docs/MINING.md.
  function startIsDisabled(): boolean | undefined {
    if (stopped == null) return false;
    if (!stopped) return running || waitingForPool;
    return reason !== 'userRequest' && !chainFailed && !needsClear;
  }
  const startDisabled = startIsDisabled();
  // Stop does not consult running: it asserts the operator stop, which
  // also interrupts bring-up and the automatic retries before mining starts.
  const stopDisabled = stopped ?? false;

  function close() {
    setOpen(false);
    setConfirming(null);
    setMsg('');
  }

  function toggle() {
    open ? close() : setOpen(true);
  }

  useEffect(() => {
    // Close when a click lands outside the menu wrapper. The toggle
    // button and menu items live inside wrapRef, so their clicks never
    // trip this.
    function onWindowClick(event: MouseEvent) {
      // `contains` wants a Node; a click target is always one in
      // practice (it comes from the DOM event dispatch), just typed
      // more loosely as EventTarget.
      if (open && wrapRef.current && !wrapRef.current.contains(event.target as Node)) close();
    }
    function onKey(event: KeyboardEvent) {
      if (event.key === 'Escape' && open) close();
    }
    addEventListener('click', onWindowClick);
    addEventListener('keydown', onKey);
    return () => {
      removeEventListener('click', onWindowClick);
      removeEventListener('keydown', onKey);
    };
  }, [open]);

  async function act(path: string, label: string, onConflict?: () => void) {
    if (inFlight) return;
    setInFlight(true);
    setMsg('');
    try {
      await postJSON(path, {});
      close();
    } catch (error) {
      // A 409 means the board's state moved between the last poll and
      // this click. The action needs a step this menu already has, so
      // open it instead of reporting a failure the operator can do
      // nothing with. Every other failure gets this menu's own words:
      // the API message is a fragment and a dropped connection yields
      // the browser's own wording, and neither reads as operator text.
      if (onConflict && error instanceof ApiError && error.status === 409) {
        onConflict();
        return;
      }
      setMsg(`${label} failed. Try again.`);
    } finally {
      setInFlight(false);
    }
  }

  async function confirmRestart() {
    if (inFlight) return;
    setInFlight(true);
    setMsg('');
    try {
      await postJSON('/api/system/restart', {});
      close();
      boardNotice(
        'Restarting',
        'The board is rebooting. It can take up to 30 seconds to become reachable, then log in again.',
        true
      );
    } catch (_) {
      setMsg('Could not reach the board to restart. Try again.');
    } finally {
      setInFlight(false);
    }
  }

  return (
    <div class="actWrap" ref={wrapRef}>
      <button
        type="button"
        class="navBtn actBtn"
        aria-haspopup="true"
        aria-expanded={open}
        aria-label="Miner action menu"
        title="Miner actions"
        onClick={toggle}
      >
        <svg class="navIcon" aria-hidden="true">
          <use href="#iAction" />
        </svg>
      </button>

      <div class={'actMenu' + (open ? '' : ' hide')}>
        <button
          type="button"
          class={'actItem' + (confirming ? ' hide' : '')}
          disabled={startDisabled}
          onClick={() => {
            if (needsClear) {
              setConfirming('thermal');
              setMsg('');
              return;
            }
            act('/api/system/start', 'Start', () => setConfirming('thermal'));
          }}
        >
          <svg class="navIcon" aria-hidden="true">
            <use href="#iPlay" />
          </svg>
          <span>{needsClear ? 'Start…' : 'Start'}</span>
        </button>
        <button
          type="button"
          class={'actItem' + (confirming ? ' hide' : '')}
          disabled={stopDisabled}
          onClick={() => act('/api/system/stop', 'Stop')}
        >
          <svg class="navIcon" aria-hidden="true">
            <use href="#iPause" />
          </svg>
          <span>Stop</span>
        </button>
        <button
          type="button"
          class={'actItem' + (confirming ? ' hide' : '')}
          onClick={() => {
            setConfirming('restart');
            setMsg('');
          }}
        >
          <svg class="navIcon" aria-hidden="true">
            <use href="#iRestart" />
          </svg>
          <span>Restart…</span>
        </button>

        <div class={'actConfirm' + (confirming === 'thermal' ? '' : ' hide')}>
          {unreadable ? (
            <p class="actConfirmText">
              The board stopped because it had no temperature reading. A board whose chips measure
              the temperature cannot read it with the power off, so this stop does not end by
              itself there. Mining starts again unless another problem still stops it. If no
              reading arrives, it stops again.
            </p>
          ) : (
            <p class="actConfirmText">
              {noReading
                ? 'The chip temperature stopped when the board stopped. It cannot show if the chips are cool now.' +
                  (temperature?.ambient != null
                    ? ' The ambient temperature still updates, but it shows the air around the board and not the chips.'
                    : '')
                : 'The chips still report the temperature that tripped this stop.'}{' '}
              Check the fans and the airflow by hand before clearing it. Mining starts again unless
              another problem still stops it. If the chips are still hot, it stops again.
            </p>
          )}
          <button
            type="button"
            class="actItem btnDanger"
            onClick={() => act('/api/system/thermal/clear', 'Clear stop')}
          >
            Clear and start mining
          </button>
          <button type="button" class="actItem btnSecondary" onClick={() => setConfirming(null)}>
            Cancel
          </button>
        </div>

        <div class={'actConfirm' + (confirming === 'restart' ? '' : ' hide')}>
          <p class="actConfirmText">
            Restarts the entire board. Mining stops until the board comes back (~30 s).
          </p>
          <button type="button" class="actItem btnDanger" onClick={confirmRestart}>
            Confirm restart
          </button>
          <button type="button" class="actItem btnSecondary" onClick={() => setConfirming(null)}>
            Cancel
          </button>
        </div>

        {msg && (
          <p class="actMsg" role="status" aria-live="polite">
            {msg}
          </p>
        )}
      </div>
    </div>
  );
}
