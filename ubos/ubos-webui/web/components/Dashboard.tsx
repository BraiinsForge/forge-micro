import { useEffect, useState } from 'preact/hooks';
import type { ComponentChildren } from 'preact';
import Chart from './Chart';
import { useDash } from '../lib/store';
import { getConfig } from '../lib/api';
import { toast } from '../lib/toast';
import { fmtHr, fmtUp, fmtPower, fmtVolts } from '../lib/format';
import { MC_PER_C, MINING_STATE_CLASS, MINING_STATE_LABEL, STOP_LABEL, SOURCE_LABEL, SOURCES } from '../lib/types';
import type { ChainInfo, CoolingConfig, Hardware, Info, Source, SystemInfo } from '../lib/types';

// The colour of each kind's temperature line. The temperature card puts
// a dot of it before the reading the fan follows.
// Neither hue reads as hot or as a status, so a line never looks like
// the green or red that the card gives a reading.
const TEMP_COLOR: Record<Source, string> = { chip: '#d946ef', hashboard: '#0891b2' };

// A pool slot's display metadata, derived from GET /api/config. `null`
// means the slot answered but is unconfigured; `undefined` (the initial
// state) means the config fetch has not resolved yet.
interface PoolMeta {
  host: string;
  port: number;
  user: string;
  sv2: boolean;
}

interface Status {
  text: string;
  cls: string;
  // False while the state is not known yet: the text is then the same
  // placeholder the other empty cells show, and a dot would colour it.
  dot?: boolean;
}

function statusOf(info: Info | null): Status {
  if (!info || info.stopped == null) return { text: '–', cls: '', dot: false };
  if (info.stopped) {
    return {
      // The union covers the reasons this page knows. The string comes
      // from the board, and a firmware ahead of its bundled dashboard
      // sends one the map lacks, so that reads as a plain stop rather
      // than an empty status.
      text: info.stop_reason ? (STOP_LABEL[info.stop_reason] ?? 'Stopped') : 'Stopped',
      cls: info.stop_reason === 'userRequest' ? 'stopped' : 'warn',
    };
  }
  // The stop axis above is the operator's and the safety loops'; the
  // miner's own lifecycle below says where bring-up stands. A state
  // this page lacks reads as a plain stop, as `STOP_LABEL` does.
  const state = info.mining_state ?? 'stopped';
  return {
    text: MINING_STATE_LABEL[state] ?? MINING_STATE_LABEL.stopped,
    cls: MINING_STATE_CLASS[state] ?? MINING_STATE_CLASS.stopped,
  };
}

// The board reports one entry per chain it actually owns, so the card
// shows every entry the API returns.
function visibleChains(info: Info | null): ChainInfo[] {
  return info?.chains ?? [];
}

function chainStatus(state: ChainInfo['state']): Status {
  switch (state) {
    case 'present':
      return { cls: 'live', text: 'Alive' };
    case 'absent':
      return { cls: 'empty', text: 'Absent' };
    case 'faulted':
      return { cls: 'fault', text: 'Faulted' };
    default:
      return { cls: 'unknown', text: '—', dot: false };
  }
}

interface RowProps {
  label: string;
  value: string;
}

// One field of the Hardware card: the label over the value, so a long
// value takes the whole width of the card. A value that still does not
// fit ends in an ellipsis, so the field carries it whole as its tooltip.
// A known value copies through the button beside its label.
function Row({ label, value }: RowProps) {
  return (
    <div class="row" title={`${label}: ${value}`}>
      <div class="k">
        {label}
        {value !== '–' && (
          <button type="button" class="navBtn" title="Copy" aria-label={`Copy ${label}`} onClick={() => copyText(value)}>
            <svg class="navIcon" aria-hidden="true">
              <use href="#iCopy" />
            </svg>
          </button>
        )}
      </div>
      <div class="v">{value}</div>
    </div>
  );
}

interface TileProps {
  label: string;
  value: ComponentChildren;
  /** The tooltip text, where the value is markup rather than text. */
  tip?: string;
  cls?: string;
}

// One live reading of the side panel: the label over the value.
function Tile({ label, value, tip, cls }: TileProps) {
  const text = tip ?? (typeof value === 'string' ? value : null);
  return (
    <div class={'tl' + (cls ? ' ' + cls : '')} title={text ? `${label}: ${text}` : label}>
      <div class="k">{label}</div>
      <div class="v">{value}</div>
    </div>
  );
}

// Put a text on the clipboard through a selected text area. The board
// serves plain HTTP, where the browser offers no Clipboard API.
function copyText(text: string) {
  const area = document.createElement('textarea');
  area.value = text;
  // Fixed in the corner and read-only, so the focus that select() moves
  // to it neither scrolls the page nor opens a phone's keyboard.
  area.readOnly = true;
  area.style.cssText = 'position:fixed;top:0;opacity:0';
  document.body.appendChild(area);
  area.select();
  // iOS Safari selects nothing in a read-only field on select() alone.
  area.setSelectionRange(0, text.length);
  const copied = document.execCommand('copy');
  area.remove();
  if (copied) toast.ok('Copied to the clipboard');
  else toast.err('Could not copy to the clipboard');
}

// A serial differs between boards mostly at its end, so the short form
// keeps the end; the tooltip and the copy carry the whole serial.
const shortSerial = (id: string) => (id.length > 9 ? id.slice(0, 4) + '…' + id.slice(-4) : id);

// The value a reading is held to, after the reading and dimmed so the
// reading leads; nothing where the board has no target.
const target = (value: string) => value !== '–' && <span class="tg"> / {value}</span>;

// The same reading and target as the tooltip text of a tile.
const targetTip = (reading: string, value: string) => (value === '–' ? reading : `${reading} / ${value}`);

// The board's stop thresholds, one for each kind of reading it measures
// whose threshold is on.
// The temperature card turns red when the hottest reading of a kind
// reaches the threshold of that kind.
interface TempThresholds {
  hashboardC: number | null;
  chipC: number | null;
}

/** A threshold in degrees, or null where the machine has none. */
const celsius = (millicelsius: number | null) => (millicelsius === null ? null : millicelsius / MC_PER_C);

function StatusDot({ text, dot = true }: { text: string; dot?: boolean }) {
  return (
    <span class="ps">
      {dot && <span class="pd" />}
      <span>{text}</span>
    </span>
  );
}

export interface DashboardProps {
  shown: boolean;
  /** The one read of `GET /api/system/info`; `null` until it answers. */
  sys: SystemInfo | null;
  /** The read of `GET /api/system/hardware`; `null` until it answers. */
  hw: Hardware | null;
}

export default function Dashboard({ shown, sys, hw }: DashboardProps) {
  const dash = useDash();
  const info = dash.info;
  const temperature = dash.temperature;
  const status = statusOf(info);
  // The PSU feeds every chain, so each chain shows its one measured
  // voltage over the voltage it was set to, whatever the chain's state,
  // because a fault is when the reading is needed.
  const voltage = fmtVolts(info?.psu_voltage_measured_mv);
  const voltageSet = fmtVolts(info?.psu_voltage_set_mv);
  // The serials are positional over every slot the board has.
  const boards = hw?.hashboards;
  // Joules per terahash from the power the PSU draws, so it counts what
  // the machine costs at the wall; W / (TH/s) is J/TH.
  const efficiency =
    info?.wall_power_mw && info.hashrate ? (info.wall_power_mw / 1000 / (info.hashrate / 1e12)).toFixed(1) + ' J/TH' : '–';

  const [poolCfg, setPoolCfg] = useState<(PoolMeta | null | undefined)[]>([undefined, undefined, undefined]);
  const [tempThresh, setTempThresh] = useState<TempThresholds | null>(null);
  const [cooling, setCooling] = useState<CoolingConfig | null>(null);
  const [cursor, setCursor] = useState<number | null>(null);

  // Re-read on every return to the view: the dashboard stays mounted while
  // hidden, so a config edit would otherwise show only after a reload.
  useEffect(() => {
    if (!shown) return;
    (async () => {
      try {
        const data = await getConfig();
        const pools = data.pool || [];
        setPoolCfg(
          [0, 1, 2].map((slot): PoolMeta | null => {
            const pool = pools[slot];
            if (!pool) return null;
            return {
              host: pool.host,
              port: pool.port,
              user: pool.user || '',
              sv2: !!(pool.protocol && 'Sv2' in pool.protocol),
            };
          })
        );
        if (data.thermal) {
          setTempThresh({
            hashboardC: celsius(data.thermal.dangerous_hashboard_temp),
            chipC: celsius(data.thermal.dangerous_chip_temp),
          });
        }
        if (data.cooling) setCooling(data.cooling);
      } catch (_) {
        /* leave labels blank; the poll still drives alive/dead */
      }
    })();
  }, [shown]);

  const controlTarget = cooling?.target;
  // One line for each kind with a reading in the hold, at its hottest,
  // which the stop judges and whose low-pass the fan follows.
  const tempLines = SOURCES.map((kind) => ({ kind, buf: dash.temp[kind] }))
    .filter(({ buf }) => buf.some((value) => value != null))
    .map(({ kind, buf }) => ({
      buf,
      color: TEMP_COLOR[kind],
      label: `${SOURCE_LABEL[kind]} Temp. (°C)`,
      tip: `${SOURCE_LABEL[kind]} max (°C)`,
    }));
  // The kind the fan follows, or the target's kind while it follows none,
  // which then has no target in force.
  const active = temperature?.controlSource;
  const cardKind = active ?? controlTarget?.source;
  const cardTemp = cardKind ? temperature?.[`${cardKind}Max`] : null;
  const cardTarget = active && controlTarget ? `${controlTarget.temp / MC_PER_C} °C` : '–';

  function tempCls(): string {
    if (cardTemp == null || !tempThresh) return '';
    const hot = (value: number | null | undefined, limit: number | null) =>
      value != null && limit !== null && value >= limit;
    return hot(temperature?.chipMax, tempThresh.chipC) ||
      hot(temperature?.hashboardMax, tempThresh.hashboardC)
      ? 'temp-red'
      : 'temp-ok';
  }

  function poolState(slot: number): Status {
    const mask = (info?.pools ?? 0) | 0;
    const alive = (mask >> slot) & 1;
    const meta = poolCfg[slot];
    if (alive && info?.running && info.chains?.some((chain) => chain.pool === slot)) {
      return { cls: 'live', text: 'Mining' };
    }
    if (alive) return { cls: 'live', text: 'Alive' };
    if (meta === null) return { cls: 'empty', text: 'Empty' };
    return { cls: '', text: 'Dead' };
  }

  return (
    <>
      {/* The product name and the nominal hashrate title the page, so an
          operator can match it to the sticker on the machine. */}
      <div class="ph">
        <div class="k">
          {info?.product_name || '–'}
          {info?.nominal_hashrate ? <span class="tg"> ({fmtHr(info.nominal_hashrate)})</span> : null}
        </div>
      </div>
      <div class="left" onPointerLeave={() => setCursor(null)}>
        <Chart
          lines={[{ buf: dash.hr, color: '#6b50ff', label: 'Hashrate (TH/s)' }]}
          min={0}
          max={2e12}
          minSpan={2e11}
          axis={(v) => {
            const t = v / 1e12;
            return Number.isInteger(t) ? t.toFixed(0) : t.toFixed(1);
          }}
          val={fmtHr}
          cursor={cursor}
          onCursor={setCursor}
        />
        <Chart
          lines={tempLines}
          min={20}
          max={100}
          minSpan={20}
          axis={(v) => String(v)}
          val={(v) => v + ' °C'}
          cursor={cursor}
          onCursor={setCursor}
        />
        <Chart
          lines={[
            { buf: dash.wall, color: '#f9c74f', label: 'Wall power (W)' },
            { buf: dash.rail, color: '#4cc9f0', label: 'Rail power (W)' },
          ]}
          min={0}
          max={60}
          minSpan={10}
          axis={(v) => String(v)}
          val={(v) => v.toFixed(0) + ' W'}
          cursor={cursor}
          onCursor={setCursor}
        />
      </div>

      <aside class="side">
        {/* The live readings as tiles, two to a line, in the order an
            operator scans them. */}
        <div class="tiles">
          <Tile label="Hashrate" value={fmtHr(info?.hashrate)} />
          <Tile
            label="Status"
            value={<StatusDot text={status.text} dot={status.dot} />}
            tip={status.text}
            cls={'lkc' + (status.cls === 'running' ? ' live' : status.cls ? ' dead' : '')}
          />
          <Tile
            label="Power"
            value={
              <>
                {fmtPower(info?.wall_power_mw)}
                {target(fmtPower(info?.power_target_mw))}
              </>
            }
            tip={targetTip(fmtPower(info?.wall_power_mw), fmtPower(info?.power_target_mw))}
          />
          <Tile label="Efficiency" value={efficiency} />
          <Tile
            label="Temperature"
            value={
              cardKind && cardTemp != null ? (
                <span class="ps">
                  <span class="pd" style={{ background: TEMP_COLOR[cardKind] }} />
                  <span>
                    <span class={tempCls()}>{cardTemp} °C</span>
                    {target(cardTarget)}
                  </span>
                </span>
              ) : (
                '–'
              )
            }
            tip={cardKind && cardTemp != null ? targetTip(cardTemp + ' °C', cardTarget) : undefined}
          />
          {/* The speed the fans turn at, over the duty they are driven
              at. */}
          <Tile
            label="Fans"
            value={
              <>
                {info?.fan_rpm ? info.fan_rpm + ' RPM' : '–'}
                {target(info?.fan_pwm ? info.fan_pwm + ' %' : '–')}
              </>
            }
            tip={targetTip(info?.fan_rpm ? info.fan_rpm + ' RPM' : '–', info?.fan_pwm ? info.fan_pwm + ' %' : '–')}
          />
          <Tile label="Ambient" value={temperature?.ambient != null ? temperature.ambient + ' °C' : '–'} />
          <Tile label="Uptime" value={fmtUp(info?.uptime)} />
        </div>
        <div class="hw">
          <div class="ph">
            <div class="k">Hardware</div>
          </div>
          <div class="card">
            <div class="pair">
              <Row label="IP" value={info?.ip || '–'} />
              <Row label="MAC" value={info?.mac || '–'} />
            </div>
            <Row label="Hostname" value={sys?.hostname || '–'} />
            <Row label="Hardware ID" value={hw?.hardwareId || '–'} />
            <Row label="PSU" value={hw?.psuModel || '–'} />
          </div>
        </div>
      </aside>

      {/* The whole card opens the configuration of the pools. */}
      <a class="card pools" href="#config/pools" title="Configure the pools">
        <div class="ph">
          <div class="k">Pools</div>
        </div>
        <div class="ptr">
          <span>URL</span>
          <span>Protocol</span>
          <span>User</span>
          <span>Status</span>
        </div>
        {[0, 1, 2].map((slot) => {
          const st = poolState(slot);
          const meta = poolCfg[slot];
          return (
            <div class={'pool ' + st.cls} key={slot}>
              <span>{meta ? `${meta.host}:${meta.port}` : meta === null ? 'not configured' : ''}</span>
              <span>{meta ? (meta.sv2 ? 'SV2' : 'SV1') : '—'}</span>
              <span>{meta?.user || '—'}</span>
              <StatusDot text={st.text} />
            </div>
          );
        })}
      </a>

      {visibleChains(info).length > 0 && (
        <div class="card hbs">
          <div class="ph">
            <div class="k">Hashboards</div>
          </div>
          <div class="htr">
            <span>Chain</span>
            <span>Serial</span>
            <span>Chips</span>
            <span>Frequency</span>
            <span>Voltage</span>
            <span>Hashrate</span>
            <span>Hottest</span>
            <span>Status</span>
          </div>
          {visibleChains(info).map((chain) => {
            const st = chainStatus(chain.state);
            const present = chain.state === 'present';
            const hottest = chain.hottest_chip_c;
            const id = boards?.[chain.chain]?.serial;
            return (
              <div class={'hb ' + st.cls} key={chain.chain}>
                <span>{chain.chain}</span>
                <span>
                  {id ? (
                    <button type="button" class="sn" title={id} aria-label={`Copy the serial ${id}`} onClick={() => copyText(id)}>
                      {shortSerial(id)}
                      <svg class="navIcon" aria-hidden="true">
                        <use href="#iCopy" />
                      </svg>
                    </button>
                  ) : (
                    '—'
                  )}
                </span>
                <span>{present ? chain.chips : '—'}</span>
                <span>{present ? chain.frequency_khz / 1000 + ' MHz' : '—'}</span>
                <span>
                  {voltage}
                  {target(voltageSet)}
                </span>
                <span>{present ? fmtHr(chain.hashrate) : '—'}</span>
                <span>{present && hottest != null ? hottest + ' °C' : '—'}</span>
                <StatusDot text={st.text} dot={st.dot} />
              </div>
            );
          })}
        </div>
      )}
    </>
  );
}
