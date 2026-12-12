# Architecture: stratum-client + ASIC mock

Visual reference for the stratum stack. This file is the picture;
`plan/STRATUM_IMPLEMENTATION_PLAN.md` is the historical rationale. Kept
aligned with the code in `ubos/stratum-client` — when the two
disagree, the code wins and this file needs a patch.

The pictures span six crates: `mining-protocol`, `stratum-v1`,
`stratum-v2`, `stratum-client`, `ubos-mining` and `host-runner`. The
rustdoc of each crate states the facts of that crate.

## System overview

```
═════════════════════════════════════════════════════════════════════════════
                  POOL  (V1 JSON-RPC  or  V2 binary+noise)
═════════════════════════════════════════════════════════════════════════════
                            ▲                    │
              encoded submit│                    │ encrypted/plain frames
                            │                    ▼
                     ┌─────────────────────────────────┐
                     │   embassy-net::TcpSocket        │
                     │   impls embedded_io_async::*    │  ← firmware-owned
                     └─────────────────────────────────┘
                            ▲                    │
                            │                    ▼
   ┌─────────────────────────────────────────────────────────────────────┐
   │           MiningClient adapter   (V1 OR V2)                         │
   │           [stratum-v1 OR stratum-v2 — only place protocol lives]    │
   │                                                                     │
   │   wire_buffer: [u8; N]    ← raw frame; AEAD-decrypted in place (V2) │
   │   decode_scratch          ← V1 only: hex-decoded prev_hash etc.     │
   │   JobId map: [(JobId, wire_id); 2]   stamped on visit_new_job       │
   │                                                                     │
   │   V1 specifics:           V2 specifics:                             │
   │     LineBuffer              Noise TransportState (nonces, keys)     │
   │     JSON-RPC seq_id         EncryptedCodec, channel_id, seq_num     │
   │     hex / per-u32 swap      secp256k1 verify ctx (Authenticator)    │
   │                                                                     │
   │   connect(t)  :  V2 noise handshake; V1 no-op                       │
   │   drive(t)    :  read bytes → wire_buffer, decrypt header (stash)   │
   │   accept(v)   :  AEAD-open payload, parse, translate to MiningJob,  │
   │                  call visitor    ◄── borrow scope ENDS at return    │
   │   submit(s)   :  encode Share → wire bytes → t.write_all            │
   │   send_extension(f): seal a foreign frame into the same slot        │
   └─────────────────────────────────────────────────────────────────────┘
        ▲                                 │
        │ submit(&Share)                  │ visit_new_job(MiningJob<'_>)
        │ send_extension(&ExtensionFrame) │ visit_session_update(...)
        │                                 │ visit_submit_result(...)
        │                                 │ visit_extension_frame(...)
        │                                 ▼
   ┌─────────────────────────────────────────────────────────────────────┐
   │                       stratum-client                                │
   │      [crate: stratum-client — protocol-agnostic from here on]       │
   │                                                                     │
   │   ┌─────────────────────────────────────────────────────────┐       │
   │   │ run_stratum_client — one loop per pool session, five    │       │
   │   │ wake sources (asic = PoolHandle for this pool's slot)   │       │
   │   │   loop {                                                │       │
   │   │     offer extension.outbound() → client.send_extension  │       │
   │   │     select5(                                            │       │
   │   │       client.drive(t)       → client.accept(state, ext) │       │
   │   │       asic.take_solution()  → handle_solution(state)    │       │
   │   │       work_ticker → state.publish_work(asic, step)      │       │
   │   │       wake (ext deadline)   → extension.tick()          │       │
   │   │       hold_over             → record pool_connected     │       │
   │   │     )                                                   │       │
   │   │   }                                                     │       │
   │   └─────────────────────────────────────────────────────────┘       │
   │                                                                     │
   │   visit_new_job (Visitor):        state.publish_work (work tick):   │
   │     slot = job_ring.next_slot()     slot = job_ring.current()?      │
   │     merkle.compute(en2 = zeros)     slot.ntime_offset += 1          │
   │       → slot.merkle_root              (capped NTIME_ROLL_MAX_SECS)  │
   │     slot.prev_hash = *job.ph        id = next_assignment_id++       │
   │     slot.target    = *job.target    work_ring.put(OutstandingWork{  │
   │     slot.{version, nbits} = ...       id, slot.job_id,              │
   │     slot.ntime_base = job.ntime       extranonce_2 = zeros })       │
   │     slot.ntime_offset = 0           asic.publish_work(              │
   │     slot.valid = true                 WorkAssignment{ id,           │
   │     if clean_jobs:                      prev_hash, merkle_root,     │
   │       job_ring.invalidate_previous()    target, version, nbits,     │
   │                                         ntime = base + offset })    │
   │   handle_solution (chip found something):                           │
   │     work = work_ring.lookup(sol.assignment_id)? else drop (rotated) │
   │     job_ring.is_valid(work.job_id)?         else drop (clean_jobs)  │
   │     client.submit(&Share{ id: work.job_id,                          │
   │       nonce: sol.nonce, ntime: sol.ntime,                           │
   │       version_bits: sol.version_bits,                               │
   │       extranonce_2: &work.extranonce_2 })                           │
   │                                                                     │
   │   visit_session_update: difficulty.  visit_submit_result: counters. │
   │                                                                     │
   │   ┌──────────────────────┐    ┌──────────────────────────────┐      │
   │   │ JobRing<2> rotating  │    │ WorkRing<8>  FIFO            │      │
   │   │ pool's last 2 jobs   │    │ outstanding ASIC work        │      │
   │   │ JobSlot:             │    │   assignment_id u32 → {      │      │
   │   │   job_id, valid      │    │     job_id: JobId,           │      │
   │   │   prev_hash[32]      │    │     extranonce_2: hl::Vec }  │      │
   │   │   target[32]         │    │                              │      │
   │   │   merkle_root[32]    │    │ ntime / version_bits are NOT │      │
   │   │   version, nbits     │    │ stored here: the Solution    │      │
   │   │   ntime_base         │    │ echoes whichever values the  │      │
   │   │   ntime_offset       │    │ ASIC actually hashed with    │      │
   │   │   en2_size, clean    │    └──────────────────────────────┘      │
   │   └──────────────────────┘                                          │
   └─────────────────────┬────────────────────────────────────────┬──────┘
                         │                                        ▲
                         │ StratumState::publish_work(asic, step) │
                         │   → work[slot] (unconditional)         │
                         ▼                                        │
   ┌─────────────────────────────────────────────────────────────────────┐
   │        AsicSession<N, CHAINS>   (one channel pair per pool slot)    │
   │      [in stratum-client; passed as &'static to both sides;          │
   │       each session sees only its slot through a PoolHandle]         │
   │                                                                     │
   │   work: [Watch<CSRawMutex, WorkAssignment, MAX_CHAINS>; N]          │
   │         session slot writes latest  →  each chain's own serial      │
   │         actor reads the scheduler-chosen slot's cell per work tick  │
   │         (the pool switch; sessions stay policy-free); the receiver  │
   │         count is `ubos_machine::MAX_CHAINS`, one per chain per slot │
   │                                                                     │
   │   solutions: [Channel<CSRawMutex, Solution, 8>; N]                  │
   │              ASIC routes each solution to the slot that dispatched  │
   │              the originating work  →  that session submits it       │
   └─────────────────────────────────────────────────────────────────────┘
                         │                                        ▲
                         │ each chain's receiver reads             │
                         │   work[scheduler.evaluate()]           │
                         │   .try_get() per work tick             │
                         │   (nothing dispatchable → skip tick)   │
                         ▼                                        │
   ┌─────────────────────────────────────────────────────────────────────┐
   │  one serial actor per chain (ubos-mining) or inline CPU mock         │
   │   [ubos-mining crate on hardware; host-runner::cpu_mock as fallback] │
   │                                                                     │
   │   Each chain's actor loop:                                          │
   │     if work_receiver.try_changed() {                                │
   │         current = new_work; nonce_start = 0                         │
   │     }                                                               │
   │     header = build_header(current)   ← memcpy fields, no swaps      │
   │     for nonce in nonce_start..nonce_start + CHUNK {                 │
   │         h = sha256d(header_with_nonce)                              │
   │         if h <= current.target {                                    │
   │             solutions.try_send(Solution {                           │
   │                 assignment_id: current.assignment_id,               │
   │                 nonce,                                              │
   │                 ntime: current.ntime,                               │
   │                 version_bits: 0,                                    │
   │             })                                                      │
   │         }                                                           │
   │     }                                                               │
   │     yield (); poll work cell at chunk boundary (~100 ms wall clock) │
   └─────────────────────────────────────────────────────────────────────┘
```

## Why two rings: two coordinate systems

`StratumState` translates between the coordinates of the pool and the
coordinates of the chip. The rustdoc of `stratum-client` states each
part:

| Fact | Module doc |
|------|------------|
| The two coordinate systems and the two gates against a stale solution | `ubos/stratum-client/src/state.rs` |
| Why the job ring has two slots | `ubos/stratum-client/src/job_ring.rs` |
| What the slots of the work ring buy | `ubos/stratum-client/src/work_ring.rs` |
| Who rolls the ntime | `ubos/stratum-client/src/ntime.rs` |
| When the stale solutions become an event | `ubos/stratum-client/src/metrics.rs` |
| Why work has a latest-wins cell and a solution has a queue | `ubos/stratum-client/src/asic_session.rs` |

Multipool multiplies the seam, not the loop: `AsicSession<N, CHAINS>`
holds one work/solution pair per pool slot, every configured pool runs its
own unchanged `run_stratum_client` session against its `PoolHandle`,
and so does the fee pool a board runs, at its last slot after the
operator's (the fee slot section of `docs/MULTIPOOL_DESIGN.md`),
and the runtime pool switch lives entirely on the consumer side — each
chain's own serial actor asks its `Scheduler` at each work tick which
slot to serve and pulls from that slot's cell. The `RatioScheduler`
splits delivered work between the slots at the per-pool `weight` ratio
set in the config, fed back by difficulty-1 chip shares; weight-0 slots
are failover backups (see `docs/MULTIPOOL_DESIGN.md`, work-scheduler
and config-driven weights sections). Each chain's serial actor keeps
its own registry that records which slot each dispatch came from,
so a solution returns to the session that owns the work even if the
scheduler moved on while the chip was hashing; that session still
submits its in-flight shares over its open connection. A session
clears its cell on teardown, and every chain's actor routes around empty
cells, so a dead pool's last job is never re-fed to the chip. A job
key names an assignment, not a tick: a tick that repeats the
assignment in flight goes out under the same key, so the keys advance
with the work, and a chip family that keeps one header for a whole
pool job never has the key it is still echoing retired under it.

## Cycle frequencies

| Loop | Period | Driver |
|------|--------|--------|
| Pool I/O | event-driven | network bytes arriving / Solution arriving in `select5` |
| Stratum visitor dispatch | per frame | inside `accept()` |
| Work publish | 1 Hz with `NtimeRoll::Host`, once per job with `Chip` | `work_ticker` arm of the same `select5` loop |
| Extension wake | the extension's deadline while it has no pending frame | fourth arm of `select5` |
| Connected hold | once per session, `CONNECTED_HOLD` after the first job | fifth arm of `select5` |
| Pool counter push | 2 s | `PoolHandle::push_counters_periodically`, selected beside each session by the pool session task |
| ASIC poll for work change | ~100 ms | yield boundary in CPU mock; polling cadence in real driver |
| ASIC produces solutions | as found | non-blocking `try_send` into the channel |
| Pool switch takes effect | next work tick | `dispatch_work` asks the scheduler before each dispatch |

## Where the protocols enter

```
                       trait MiningClient
                       (mining-protocol crate)
                          /          \
                         /            \
              ┌────────────────┐    ┌────────────────┐
              │   stratum-v1   │    │   stratum-v2   │
              │                │    │                │
              │  JSON-RPC      │    │  ii-sv2        │
              │  LineBuffer    │    │  Noise NX      │
              │  hex codec     │    │  EncryptedCodec│
              │  set_difficulty│    │  SetTarget     │
              │   ↓ float      │    │   ↓ &[u8;32]   │
              │  target_from_  │    │  passthrough   │
              │     diff       │    │                │
              │  prev_hash:    │    │  prev_hash:    │
              │   per-u32 swap │    │   passthrough  │
              └────────────────┘    └────────────────┘
                         \            /
                          \          /
                           \        /
                    borrowed MiningJob<'_>
                    (canonical block-header byte order,
                     binary not hex, JobId not strings)
                            │
                            ▼
                     stratum-client visitor
                  (protocol-agnostic from here on)
```

The two adapters are the only code in the system that knows about
JSON-RPC vs binary, hex vs binary, V1 byte-swap, noise crypto,
channel_id, etc. From the visitor downward (stratum-client →
AsicSession → ASIC mock) the only protocol-aware calls are
`MiningClient::submit(&Share)` and `send_extension(&ExtensionFrame)`,
which route back into the adapter for encoding.

A second protocol can ride the same session. The seam carries it as
opaque frames: `MiningClient::send_extension` seals one frame of any
other extension into the outbound slot, and `accept` hands every
frame of another extension to `visit_extension_frame` instead of the
mining dispatch. `SessionExtension` in `stratum-client` is the hook
the loop drives. The loop tells it when the session connects and as
which user, hands it each foreign frame, offers the frame it holds to
the adapter when no share waits for the slot, and wakes it at its own
deadline through the fourth arm of `select5` while it holds no frame.
A session that carries nothing names `NoExtension`. The adapter never
reads a frame it carries, so the protocol stays with the code that
owns it.

The frame descriptor preserves the extension number, message type and
channel flag. A busy outbound slot returns `Busy`. A frame that exceeds
the capacity returns `BufferTooSmall`. The extension receives the result
of each accepted or rejected queue operation through `outbound_result`.

The loop retains one solution while the outbound slot is busy. It checks
the job again before each retry and gives shares priority over further
extension frames. The adapter reports `OutboundFlushed` after a write if
the receive path needs more bytes. A ready inbound frame takes priority
over that notification. The loop retries pending traffic on this progress
without a retry timer.

## Lifetime and ownership boundary

```
  wire_buffer borrow lifetime
  ───────────────────────────
  [drive() returns]
  [accept() begins]
      FrameView<'a>     ─┐
      MiningJob<'a>      │   all borrowed slices point
        prev_hash &      │   into wire_buffer (V2) or
        LazyMerkle &     │   decode_scratch (V1)
        target &         │
      visit_new_job(     │
        lazy_merkle.compute(en2 = 0, &mut slot.merkle_root)  ◄── LAST READ
        slot.prev_hash = *job.prev_hash      [memcpy 32]
        slot.target    = *job.target         [memcpy 32]
        slot.{u32 fields} = ...
      )                 ─┘
  [accept() returns]
  ───────────────────────────
  wire_buffer free for next drive()
```

Owned ring slot ≈ 150 bytes. Two slots in the JobRing = ~300 bytes.
No coinbase-sized data lives across the borrow boundary. The
merkle root is computed once, before the borrow ends; the
WorkRing slot carries the per-share submit context (job_id,
extranonce_2) so a returning Solution can reconstruct the full wire
submit via its `assignment_id`, with `ntime` and `version_bits` echoed by
the ASIC in the Solution itself.
