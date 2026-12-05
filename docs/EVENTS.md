# Event names

Status: implemented — the code wins. When this file and the code
disagree, the code is right and this file needs a patch.

The code of an event is a hash of its name. A rename changes the
code. A record that older firmware wrote then shows no text. Thus a
name is chosen with care, and a name that a release holds is not
renamed.

## The scheme

1. A name is `<subject>_<state>`.
2. The subject is first. It is the component that an operator knows:
   `pool`, `chain`, `psu`, `tuner`, `sensor`, `fan`, `hashboard`,
   `config`. If the event has an index, the subject is the thing that
   the index counts.
3. The state is last. It is a past participle or an adjective.
4. Each pair uses the two words of its row:

   | Kind of pair | Start | End |
   |---|---|---|
   | an interval that the firmware controls | `started` | `ended` |
   | a fault that a device reports | `raised` | `cleared` |
   | a link or a reading that stops | `lost` | `restored` |

   An action that fails one time has the word `failed` and no pair.
   A pair of two states uses an adjective and its opposite, as
   `usable` and `unusable`.
5. `limit` is a bound that a value must not exceed. `target` is a
   value that the tuner tries to reach. No name uses `cap`.
6. The events of one sequence share the prefix of the sequence. An
   event that the sequence records about a different subject keeps
   that subject: `tuner_power_limit_exceeded` and
   `tuner_point_restored` record in the ramp and name the tuner.

The prefix of the frequency ramp is `frequency_ramp`. Both tuners
record the ramp, and the prefix names the sequence, not the target.

## Names that stay

These names are in a release and do not follow the scheme. Each one
keeps its name, because a rename changes its code. The list covers
`ubos-mining` and `ubos-psu`. Other crates hold names that break the
scheme, and no list records them.

| Name | Rule that it breaks |
|---|---|
| `frequency_ramp_began`, `frequency_ramp_finished` | the pair words |
| `pool_available`, `pool_lost` | the pair words |
| `chain_enumerated_chips` | the state is not last |
| `chain_chip_count_mismatch` | the last word is not a state |
| `chains_parked` | the subject is plural |
| `temperature_unreadable` | the subject is not a component |
| `work_initialized`, `work_initialization_failed` | the subject is not a component |
| `tuner_fault` | the last word is not a state |

A cause is a number in the record, and the catalog holds its word. A
new word for a cause changes no code.
