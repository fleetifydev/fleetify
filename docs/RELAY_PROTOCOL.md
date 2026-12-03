# Relay protocol

How two ends talk end to end through a relay that forwards their bytes and can't read them. The crate [`crates/fleetify-relay-protocol`](../crates/fleetify-relay-protocol) implements it; this document describes every byte it puts on the wire.

Protocol version 1. Sections marked **Not yet specified** are reserved for layers that aren't written yet; nothing in them is on the wire today.

## Contents

1. [Roles and layers](#1-roles-and-layers)
2. [Conventions](#2-conventions)
3. [Versions](#3-versions)
4. [Channel messages](#4-channel-messages)
5. [The bootstrap (frozen)](#5-the-bootstrap-frozen)
6. [The handshake](#6-the-handshake)
7. [Records and rekeying](#7-records-and-rekeying)
8. [Link layer](#8-link-layer) (not yet specified)
9. [Fragmentation and multiplexing](#9-fragmentation-and-multiplexing) (not yet specified)
10. [Coalescing and padding](#10-coalescing-and-padding) (not yet specified)
11. [Schema encoding](#11-schema-encoding)
12. [The must-understand rule](#12-the-must-understand-rule)
13. [Schema 1](#13-schema-1)
14. [The conversation](#14-the-conversation)
15. [What the relay sees](#15-what-the-relay-sees)
16. [Changing the protocol](#16-changing-the-protocol)

## 1. Roles and layers

- **The desktop** starts a channel. It is the Noise *initiator*.
- **The host** is the machine that runs sessions. It answers channels and is the Noise *responder*.
- **The relay** sits between them and forwards channel messages. It can read the bootstrap (section 5) and nothing after it.

From the bottom up:

| Layer | What it does | Where |
|---|---|---|
| Transport | A connection from each end to the relay | outside this protocol |
| Link (per hop) | Ordered, acknowledged delivery of channel messages on each hop | section 8, not yet specified |
| Channel | The bootstrap, the Noise handshake, sealed records | sections 4 to 7 (`bootstrap`, `channel`) |
| Fragmentation and multiplexing | Messages cut into records; streams with credit and priority | section 9, not yet specified |
| Coalescing and padding | Fixed-tick batching, size buckets | section 10, not yet specified |
| Schema | Messages about sessions | sections 11 to 14 (`codec`, `schema`, `peer`) |

The crate is pure: it holds no socket, task or clock. Callers move the bytes and pass the time in.

## 2. Conventions

- Byte values are hexadecimal. `u8` is one byte; `u16be` is two bytes, big-endian.
- `||` joins byte strings.
- In the bootstrap and the channel, integers are fixed-width and big-endian. In the schema, integers are varints (section 11).
- "Fail" means: the end drops the channel, sends nothing more on it, and may start a new one from the bootstrap.

## 3. Versions

A protocol version is a non-zero `u16`. It fixes everything above the bootstrap: the Noise suite of the channel and the version of the schema.

| Version | Noise suite | Schema |
|---|---|---|
| 0 | never a version | |
| 1 | `Noise_IK_25519_ChaChaPoly_BLAKE2s` | 1 |
| 2 to `7fff` | unassigned | |
| `8000` to `ffff` | reserved for suites with a hybrid post-quantum key exchange | |

Each end has a *policy*: the versions it offers (1 to 32 of them) and a *minimum*, the lowest version it accepts. The minimum keeps the relay from downgrading a channel: a version below either end's minimum is never chosen.

**Selection.** The chosen version is the highest version both ends offer that is at or above both minimums. Both ends compute it the same way; section 5 says what happens when there is none.

## 4. Channel messages

Everything the channel layer sends is a *channel message*: one type byte, then a body. The link layer carries each channel message whole.

| Type | Message | Sent by | Body |
|---|---|---|---|
| `01` | Hello | desktop | section 5.1 (frozen) |
| `02` | Reply | host | section 5.2 (frozen) |
| `03` | Handshake message 1 | desktop | a Noise message, section 6 |
| `04` | Handshake message 2 | host | a Noise message, section 6 |
| `05` | Record | both | a Noise transport message, section 7 |

Any other type byte fails the channel. The order is fixed:

```
desktop                         host
   ── 01 Hello ──────────────────▶
   ◀────────────────── 02 Reply ──
   ── 03 Handshake message 1 ────▶
   ◀──── 04 Handshake message 2 ──
   ◀═════════ 05 Records ════════▶
```

A message of the wrong type for its place fails the channel. The desktop can send its first record as soon as it has read handshake message 2; the host as soon as it has sent it.

## 5. The bootstrap (frozen)

**The layout of the Hello and the Reply never changes**, in any protocol version. An end of any version can read the other's offer and answer with the versions it speaks, even when the two share none, so an end that is too old can always be told so. What later versions need to add goes in the extension block at the end of each message.

Neither message is authenticated by itself. Both go, byte for byte, into the Noise prologue (section 6.1), so a change the relay makes to either one fails the handshake.

### 5.1 Hello

| Offset | Size | Field | Rule |
|---|---|---|---|
| 0 | 1 | type | `01` |
| 1 | 4 | magic | `46 52 4c 59` (`FRLY`) |
| 5 | 2 | min_version | `u16be`: the lowest version the desktop accepts |
| 7 | 1 | offer_count `n` | 1 to 32 |
| 8 | 2·n | offers | `u16be` each, strictly ascending, none 0 |
| | 1 | org_id_len `a` | 1 to 64 |
| | a | org_id | opaque bytes: the organisation the host belongs to |
| | 1 | host_id_len `b` | 1 to 64 |
| | b | host_id | opaque bytes: the host the desktop wants |
| | 2 | ext_len `e` | `u16be`, 0 to 1024 |
| | e | ext | extension block |

**Extension block.** Version 1 sends it empty. A receiver accepts any content up to 1024 bytes and doesn't look inside; the prologue covers it like every other byte.

A Hello with a wrong type or magic, an offer list out of order, a field running past the end, or bytes after the extension block is malformed: the host fails the channel without a reply.

Example: minimum 1, offers {1}, organisation `org-1`, host `host-1` (25 bytes):

```
01 46 52 4c 59 00 01 01 00 01 05 6f 72 67 2d 31 06 68 6f 73 74 2d 31 00 00
```

### 5.2 Reply

| Offset | Size | Field | Rule |
|---|---|---|---|
| 0 | 1 | type | `02` |
| 1 | 4 | magic | `46 52 4c 59` (`FRLY`) |
| 5 | 1 | status | see below |
| 6 | 2 | chosen | `u16be`: the version chosen; non-zero exactly when status is `00` |
| 8 | 2 | min_version | `u16be`: the host's minimum |
| 10 | 1 | offer_count `n` | 1 to 32 |
| 11 | 2·n | offers | the host's versions, rules as in the Hello |
| | 2 | ext_len `e` | `u16be`, 0 to 1024 |
| | e | ext | extension block, rules as in the Hello |

| Status | Meaning |
|---|---|
| `00` | Accepted: `chosen` is the version selected by section 3. |
| `01` | No common version at or above both minimums. |
| `02` | The desktop is too old: every version it offers is below the host's minimum. |
| `03` | The host is too old: every version it speaks is below the desktop's minimum. |
| `04` | Wrong host: the organisation ID or the host ID isn't this host's. |
| other | Refused for a reason this layout doesn't name. Read as a refusal. |

The host checks the IDs first, then selects a version. On any status but `00` it sends the Reply and closes; there is no channel.

**What the desktop checks.** On status `00`, the desktop computes the selection itself from its own policy and the host's `min_version` and `offers`. If `chosen` differs, the channel fails as a downgrade. A refusal is not authenticated, since the relay can forge one, so the desktop treats it as advice (to show which end needs updating) and never offers less because of it.

Example: accepted, chosen 1, minimum 1, offers {1} (15 bytes):

```
02 46 52 4c 59 00 00 01 00 01 01 00 01 00 00
```

## 6. The handshake

Version 1 runs the Noise Protocol Framework's IK pattern with Curve25519, ChaCha20-Poly1305 and BLAKE2s: `Noise_IK_25519_ChaChaPoly_BLAKE2s`.

```
IK:
  <- s
  ...
  -> e, es, s, ss
  <- e, ee, se
```

The desktop knows the host's static public key before it starts (the `<- s` pre-message), so the host is authenticated by the first message. The desktop's static key reaches the host encrypted in that message; the host accepts only a key it knows, and checks that it belongs to the device the relay says the message came from.

Static keys are 32-byte Curve25519 keys. The implementation uses the [`snow`](https://crates.io/crates/snow) crate, pinned to an exact version (`=0.10.3`) with only this suite's primitives enabled.

### 6.1 The prologue

Both ends build the prologue from the two bootstrap messages exactly as they crossed the wire, each including its type byte:

```
prologue = "fleetify-relay-prologue"
        || u16be(len(Hello)) || Hello
        || u16be(len(Reply)) || Reply
```

The label is 23 ASCII bytes:

```
66 6c 65 65 74 69 66 79 2d 72 65 6c 61 79 2d 70 72 6f 6c 6f 67 75 65
```

The prologue thus binds the desktop's version offers and minimum, the organisation ID, the host ID, the version chosen, the host's offers and minimum, and both extension blocks. If the relay changes one byte of either bootstrap message, the two ends hash different prologues and handshake message 1 fails to authenticate at the host.

The prologue of the examples in section 5 (67 bytes):

```
66 6c 65 65 74 69 66 79 2d 72 65 6c 61 79 2d 70 72 6f 6c 6f 67 75 65
00 19 01 46 52 4c 59 00 01 01 00 01 05 6f 72 67 2d 31 06 68 6f 73 74
2d 31 00 00 00 0f 02 46 52 4c 59 00 00 01 00 01 01 00 01 00 00
```

### 6.2 Handshake messages

**Neither handshake message carries application data.** Both payloads are empty, and an end that reads a non-empty payload fails the channel. Data sent with IK's first message would be encrypted to the host's static key alone, without forward secrecy and open to replay; it is never sent.

| Channel message | Type | Noise message | Length |
|---|---|---|---|
| Handshake message 1 | `03` | `e` (32) ‖ encrypted `s` (32 + 16 tag) ‖ empty payload's tag (16) | 96 bytes, 97 with the type byte |
| Handshake message 2 | `04` | `e` (32) ‖ empty payload's tag (16) | 48 bytes, 49 with the type byte |

Message 1 is failed, without a reply, when it doesn't authenticate: a wrong host key, a changed bootstrap, or a damaged message. After message 2 both ends split the Noise state into two cipher states, one per direction, and the handshake hash (32 bytes of BLAKE2s) is available to both as a value unique to the channel.

**Replays.** The relay can replay an old message 1. The host then completes a handshake whose keys the relay can't use, since they need the desktop's ephemeral private key. No data comes with message 1, so a replay makes the host do nothing but wait: the first record from the desktop is what shows the desktop is there.

## 7. Records and rekeying

### 7.1 Records

A record is a channel message of type `05` whose body is one Noise transport message:

```
05 || ChaChaPoly(key, nonce, ad = empty, plaintext = flags || data)
```

| Part | Size | Meaning |
|---|---|---|
| type | 1 | `05` |
| ciphertext | 1 + len(data) | `flags` (1 byte) and `data`, encrypted |
| tag | 16 | Poly1305 tag |

- The Noise message is at most 65,535 bytes, so `data` is at most 65,518 bytes (65,535 − 16 − 1). Longer messages are fragmented above the channel (section 9).
- Nonces are implicit: each direction counts its records from 0 under the handshake's keys, and the count carries on through key updates. A record therefore has to arrive exactly once and in order. The link layer guarantees that (section 8); a record lost, repeated, reordered or changed fails to decrypt and fails the channel.
- `data` may be empty.

**Flags.**

| Bit | Name | Meaning |
|---|---|---|
| 0 (`01`) | key update | After this record, the sender's sending key moves forward |
| 1 to 7 | reserved | Must be 0. A record with any of them set fails the channel |

### 7.2 Key updates

A key update replaces the sending direction's key with Noise's `REKEY` of it (the key encrypting 32 zero bytes at nonce 2^64 − 1, its first 32 bytes kept). The sender sets the key-update flag on a record, encrypts the record under the old key, then updates. The receiver decrypts the record under the old key, sees the flag, then updates. Each direction updates on its own.

A sender sets the flag:

- when the record brings the records sent under the current key to the policy's limit (65,536 by default),
- when it brings the data bytes sent under the current key to the policy's limit (256 MiB by default),
- or when the caller asked for one.

### 7.3 Re-handshakes

A re-handshake runs the bootstrap and the handshake again, with fresh ephemeral keys, as a new channel. It happens:

- **on every reconnect.** A channel's keys are never carried over to a new connection;
- **on a timer.** Once a channel is older than the policy's limit (one hour by default) on the caller's clock, the implementation reports that a re-handshake is due, and the caller opens a new channel and retires the old one once its traffic has moved;
- **at once**, when the caller learns that the other end's key is no longer trusted. The caller closes the channel; nothing in the protocol announces it.

How a new channel replaces an old one on the same connection belongs to the link and multiplexing layers (sections 8 and 9).

## 8. Link layer

**Not yet specified.** This section will describe the per-hop link layer between each end and the relay: how channel messages are framed on a hop, their sequence numbers and acknowledgements, bounded queues, the reset an overflow causes (a message is never silently dropped), how a hop identifies the channel a message belongs to (so a re-handshake can run beside the channel it replaces), the cleartext fields the relay reads, and the fallback transport that reuses the same link layer. Until then, a channel message is carried whole and in order, which is all sections 4 to 7 require.

## 9. Fragmentation and multiplexing

**Not yet specified.** This section will describe what travels inside record data: schema messages cut into fragments that fit a record (65,518 bytes of data at most), streams multiplexed inside the encryption, per-stream credit windows, and priority classes under which prompts and stop commands overtake bulk transfers. It will also say on which stream each end sends its `capabilities` message, which must reach the other end before any other schema message (section 14).

## 10. Coalescing and padding

**Not yet specified.** This section will describe how streamed text is coalesced on a fixed tick and how records are padded to size buckets, so that record sizes and timing say less about the text inside them.

## 11. Schema encoding

The schema uses a tag-length-value encoding with one encoding per value.

### 11.1 Varints

A *varint* is an unsigned integer of up to 64 bits in LEB128: seven bits per byte, least significant group first, the high bit set on every byte but the last. A varint must use its shortest form (its last byte is not `00`, unless the varint is the single byte `00`), at most 10 bytes, and must not exceed 2^64 − 1.

### 11.2 Fields

A message is a sequence of fields, and nothing else:

```
field = varint(key) || varint(len) || value          (value is len bytes)
key   = (number << 1) | must_understand              (number from 1 to 2^32 − 1)
```

The must-understand bit is the key's lowest bit; section 12 says what it does. Every field has a length, so a receiver can step over one it doesn't know.

A value is one of:

| Type | Value bytes |
|---|---|
| uint | exactly one varint |
| bool | the uint 0 or 1 |
| enum | a uint (section 12 says which enums are open and which closed) |
| string | UTF-8 text |
| id | a string of 1 to 256 bytes |
| bytes | raw bytes, within the field's limit |
| message | a nested message (its fields) |
| empty | a nested message with no fields of its own |
| list | `varint(count)`, then each item as `varint(len) || item`; each item is a message |

A *union* is a message with exactly one field: the variant's number is the field's number, and its value is the variant's message.

### 11.3 One encoding per value

A decoder refuses, as malformed:

- fields out of ascending order of number, or a number repeated;
- a varint longer than its shortest form, above 64 bits, or cut short;
- a uint value with bytes after its varint, a bool other than 0 or 1;
- a field, list or list item running past the end of what holds it, or bytes left after a list's last item;
- a string that isn't UTF-8, an ID outside 1 to 256 bytes, bytes above their limit, a list above its limit;
- a known field whose must-understand bit differs from its definition;
- a required field that is absent, a union with no variant or more than one;
- a message above 4 MiB (4,194,304 bytes), or nesting deeper than 16 levels.

An encoder writes fields in ascending order, leaves an absent optional field out, writes a present one even when it is zero or empty, and gives each field the bit its definition says. So the encoding of a value is unique: the same value always has the same bytes, which can be hashed or compared.

### 11.4 Why this encoding

- **The must-understand rule is on the wire.** Every field carries its own bit, so a receiver knows, for a field it has never seen, whether it may ignore it. A general-purpose format would need the same convention layered on top of it.
- **Determinism is enforced, not hoped for.** The decoder refuses every second encoding of a value, so a value's bytes are unique without a separate canonical form.
- **Small and fully specified.** This section is the whole format. It needs no dependency, is easy to implement in another language, and gives a fuzzer a small surface.
- **Skippable.** The length on every field lets old receivers step over new fields and variants, which is how the schema grows (section 16).

## 12. The must-understand rule

Each field and union variant is defined with a must-understand bit (`M` in the tables of section 13). A receiver that meets a field or variant it doesn't know:

- **ignores it** when its bit is clear;
- **denies the message** when its bit is set.

Exceptions: the variants of a call (`CallBody`, `CommandOp`) and of a reply (`ReplyBody`, `CommandOutcome`) are never ignored, whatever their bit. A call that is partly understood can't be partly carried out, and a caller waits for its answer.

**Denying** means, by what the message is:

| Message | What the receiver does |
|---|---|
| a call | carries nothing of it out and answers with an `error` reply, code `denied` |
| a reply | fails the call it answers |
| an event | stops applying that session's events and shows that a newer version is needed; it never skips the event silently |
| anything else (`capabilities`, `close`, or an unknown top-level variant with the bit set) | sends `close` with code `denied` and closes the channel |

**Enums.** A *closed* enum (`Decision`) denies a value it doesn't know, like a must-understand field. An *open* enum keeps the value as unknown, and an unknown value changes nothing the receiver may do: an unknown `Access` grants nothing, so the receiver may watch the session but sends it no command.

**Capabilities** follow the same idea (section 13.2): an end that requires a capability the other lacks, or one the other doesn't know, is refused.

## 13. Schema 1

Every type and field below is in schema 1 (protocol version 1). `M` marks the must-understand bit. "Required" fields must be present; the others are optional. Integers that hold times are Unix milliseconds.

### 13.1 Message

The top level: a union.

| # | Variant | Type | M | Since |
|---|---|---|---|---|
| 1 | capabilities | Capabilities | M | 1 |
| 2 | call | Call | M | 1 |
| 3 | reply | Reply | M | 1 |
| 4 | event | SessionEvent | M | 1 |
| 5 | close | Close | M | 1 |

Example: a call with ID 1 that lists sessions, 50 at most (12 bytes):

```
05 0a                    field 2 (call), M, 10 bytes
   03 01 01              field 1 (call_id), M: 1
   05 05                 field 2 (body), M, 5 bytes
      03 03              field 1 (list_sessions), M, 3 bytes
         03 01 32        field 1 (limit), M: 50
```

### 13.2 Capabilities

Each end's first message.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | supported | uint (flags) | M | yes | 1 |
| 2 | required | uint (flags) | M | yes | 1 |
| 3 | software | string | | | 1 |

| Bit | Capability | Meaning |
|---|---|---|
| 0 | prompts | The host sends `prompt_opened` and takes `answer`; the desktop shows and answers prompts |
| 1 | chain_hash | Events carry `chain_hash`, and the receiver checks it |
| 2 | resume | `open_session` honours `resume_from` |
| 3 to 63 | reserved | |

An end that receives a `required` bit it doesn't support, including a bit it doesn't know, closes the channel with code `unsupported`. An end doesn't make a call that needs a capability the other end didn't list (`answer` needs prompts; `resume_from` needs resume). `software` is for diagnostics only.

### 13.3 Close

The last message before an end closes the channel.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | code | ErrorCode | M | yes | 1 |
| 2 | message | string | | | 1 |

### 13.4 Calls

**Call**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | call_id | uint | M | yes | 1 |
| 2 | body | CallBody | M | yes | 1 |

The caller numbers its calls from 1 and doesn't reuse an ID on a channel. The answer is a `reply` with the same `call_id`.

**CallBody** (union; an unknown variant is denied whatever its bit)

| # | Variant | Type | M | Since |
|---|---|---|---|---|
| 1 | list_sessions | ListSessions | M | 1 |
| 2 | open_session | OpenSession | M | 1 |
| 3 | close_session | CloseSession | M | 1 |
| 4 | command | Command | M | 1 |

**ListSessions**: the sessions the caller may see, a page at a time. Answered with `session_page`.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | limit | uint (32 bits) | M | yes | 1 |
| 2 | cursor | bytes (≤ 256) | M | | 1 |

The host returns at most `limit` sessions and never more than 500. `cursor` is the previous page's `next_cursor`, absent for the first page.

**OpenSession**: answered with `opened`, then the session's events.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | session_id | id | M | yes | 1 |
| 2 | resume_from | Position | M | | 1 |

`resume_from` is the last position the caller holds; absent, it holds nothing.

**CloseSession**: stops the events of an open session. Answered with `closed`.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | session_id | id | M | yes | 1 |

**Command**: answered with `command_result`.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | command_id | id | M | yes | 1 |
| 2 | session_id | id | M | yes | 1 |
| 3 | expires_at_ms | uint | M | yes | 1 |
| 4 | owner_epoch | uint | M | | 1 |
| 5 | op | CommandOp | M | yes | 1 |

The sender mints `command_id` and keeps it, and the first attempt's `expires_at_ms`, across retries, so the host carries a command out at most once. A command that arrives after its expiry, or that names an `owner_epoch` other than the session's, is refused.

**CommandOp** (union; an unknown variant is denied whatever its bit)

| # | Variant | Type | M | Since |
|---|---|---|---|---|
| 1 | send | SendText | M | 1 |
| 2 | interrupt | empty | M | 1 |
| 3 | stop | empty | M | 1 |
| 4 | answer | Answer | M | 1 |

`send` gives the agent a message: it starts a turn or waits behind the one in flight. `interrupt` ends the turn in flight. `stop` also drops the waiting messages and stops the session.

**SendText**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | text | string | M | yes | 1 |

**Answer**: applies only while `digest` is the digest of the request the prompt shows.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | prompt_id | id | M | yes | 1 |
| 2 | digest | string | M | yes | 1 |
| 3 | decision | Decision | M | yes | 1 |
| 4 | message | string | | | 1 |
| 5 | always_tool | string | M | | 1 |

`always_tool`, with an approval, also approves that tool's later prompts; it is must-understand because it widens what the answer allows.

### 13.5 Replies

**Reply**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | call_id | uint | M | yes | 1 |
| 2 | body | ReplyBody | M | yes | 1 |

A reply naming a call that isn't waiting for one closes the channel.

**ReplyBody** (union; an unknown variant fails the call whatever its bit)

| # | Variant | Type | M | Since |
|---|---|---|---|---|
| 1 | error | ErrorReply | M | 1 |
| 2 | session_page | SessionPage | M | 1 |
| 3 | opened | Opened | M | 1 |
| 4 | closed | empty | M | 1 |
| 5 | command_result | CommandResult | M | 1 |

**ErrorReply**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | code | ErrorCode | M | yes | 1 |
| 2 | message | string | | | 1 |

`message` is for people and logs, never parsed.

**SessionPage**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | sessions | list of SessionSummary (≤ 500) | M | yes | 1 |
| 2 | next_cursor | bytes (≤ 256) | M | | 1 |

`next_cursor` is absent on the last page.

**SessionSummary**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | session_id | id | M | yes | 1 |
| 2 | state | SessionState | M | yes | 1 |
| 3 | access | Access | M | yes | 1 |
| 4 | head | Position | M | yes | 1 |
| 5 | title | string | | | 1 |
| 6 | agent | string | | | 1 |
| 7 | model | string | | | 1 |
| 8 | created_at_ms | uint | | | 1 |
| 9 | updated_at_ms | uint | | | 1 |

`head` is the position of the last event in the session's log.

**Opened**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | session_id | id | M | yes | 1 |
| 2 | access | Access | M | yes | 1 |
| 3 | state | SessionState | M | yes | 1 |
| 4 | head | Position | M | yes | 1 |
| 5 | resumed | bool | M | yes | 1 |
| 6 | turn_command_id | id | | | 1 |

`resumed` true: the events that follow continue right after `resume_from`. False: the caller drops what it holds of the session and rebuilds it from the events that follow, which start at the beginning of the log. `turn_command_id` names the command that started the turn in flight, if one did.

**CommandResult**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | command_id | id | M | yes | 1 |
| 2 | outcome | CommandOutcome | M | yes | 1 |

**CommandOutcome** (union; an unknown variant fails the call whatever its bit)

| # | Variant | Type | M | Since |
|---|---|---|---|---|
| 1 | accepted | Accepted | M | 1 |
| 2 | duplicate | Duplicate | M | 1 |
| 3 | rejected | Rejected | M | 1 |

**Accepted**: recorded now.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | position | Position | M | yes | 1 |
| 2 | queued | bool | M | yes | 1 |

**Duplicate**: recorded before, so not carried out again.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | position | Position | M | yes | 1 |

**Rejected**: refused; nothing was recorded.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | reason | RejectReason | M | yes | 1 |

### 13.6 Events

**SessionEvent**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | session_id | id | M | yes | 1 |
| 2 | position | Position | M | yes | 1 |
| 3 | at_ms | uint | M | yes | 1 |
| 4 | body | EventBody | M | yes | 1 |
| 5 | chain_hash | bytes (≤ 64) | | | 1 |

`at_ms` is when the host recorded the event. `chain_hash` links the event to the one before it in the host's log; it is sent when both ends list the chain_hash capability.

**EventBody** (union)

| # | Variant | Type | M | Since |
|---|---|---|---|---|
| 1 | state | StateChanged | M | 1 |
| 2 | text | TextChunk | | 1 |
| 3 | tool_call | ToolCall | | 1 |
| 4 | tool_result | ToolResult | | 1 |
| 5 | command_accepted | CommandAccepted | M | 1 |
| 6 | prompt_opened | PromptOpened | M | 1 |
| 7 | prompt_resolved | PromptResolved | M | 1 |
| 8 | notice | Notice | | 1 |

A receiver skips an unknown variant whose bit is clear (it still counts the event's position as seen) and denies one whose bit is set (section 12). Display-only variants are sent with the bit clear; variants that change what a person may do are sent with it set.

**StateChanged**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | state | SessionState | M | yes | 1 |
| 2 | stage | FailStage | M | | 1 |
| 3 | reason | string | | | 1 |

`stage` comes with `failed`.

**TextChunk**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | stream | TextStream | M | yes | 1 |
| 2 | text | string | M | yes | 1 |

**ToolCall**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | tool_call_id | id | M | yes | 1 |
| 2 | name | string | M | yes | 1 |
| 3 | input_json | string | | | 1 |

**ToolResult**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | tool_call_id | id | M | yes | 1 |
| 2 | is_error | bool | M | yes | 1 |
| 3 | output | string | | | 1 |

**CommandAccepted**: a command was recorded, so everyone watching sees it.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | command_id | id | M | yes | 1 |
| 2 | kind | CommandKind | M | yes | 1 |
| 3 | queued | bool | M | yes | 1 |
| 4 | text | string | | | 1 |

**PromptOpened**: the agent asks for approval.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | prompt_id | id | M | yes | 1 |
| 2 | digest | string | M | yes | 1 |
| 3 | tool_name | string | M | | 1 |
| 4 | title | string | | | 1 |
| 5 | detail_json | string | | | 1 |
| 6 | expires_at_ms | uint | | | 1 |

**PromptResolved**: a prompt closed, answered by anyone or cancelled.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | prompt_id | id | M | yes | 1 |

**Notice**

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | level | NoticeLevel | M | yes | 1 |
| 2 | text | string | M | yes | 1 |

Example: event 7 of epoch 1 of session `s1`, the assistant text `hi` (33 bytes):

```
09 1f                          field 4 (event), M, 31 bytes
   03 02 73 31                 field 1 (session_id), M: "s1"
   05 06 03 01 01 05 01 07     field 2 (position), M: epoch 1, seq 7
   07 06 80 d0 95 ff bc 31     field 3 (at_ms), M: 1700000000000
   09 09                       field 4 (body), M, 9 bytes
      04 07                    field 2 (text), not M, 7 bytes
         03 01 01              field 1 (stream), M: assistant
         05 02 68 69           field 2 (text), M: "hi"
```

### 13.7 Shared types

**Position**: a place in a session's log.

| # | Field | Type | M | Required | Since |
|---|---|---|---|---|---|
| 1 | epoch | uint | M | yes | 1 |
| 2 | seq | uint | M | yes | 1 |

`seq` counts up from 1 over the session's life. `epoch` goes up when the host drops records a receiver may have seen; a position from an older epoch can't be continued from.

**Enums**

| Enum | Kind | Values |
|---|---|---|
| SessionState | open | 1 queued, 2 preparing, 3 running, 4 waiting_approval, 5 idle, 6 parked, 7 interrupted, 8 capped, 9 stopped, 10 failed, 11 archived |
| FailStage | open | 1 preparing, 2 environment, 3 container, 4 agent, 5 push |
| Access | open | 1 owner, 2 collaborator, 3 watcher; unknown grants nothing |
| Decision | **closed** | 1 allow, 2 deny |
| ErrorCode | open | 1 denied, 2 malformed, 3 not_found, 4 forbidden, 5 unsupported, 6 busy, 7 internal |
| RejectReason | open | 1 expired, 2 stale_owner, 3 unknown_prompt, 4 digest_mismatch, 5 not_ready, 6 forbidden |
| TextStream | open | 1 assistant, 2 thinking |
| CommandKind | open | 1 send, 2 interrupt, 3 stop, 4 answer |
| NoticeLevel | open | 1 info, 2 warning, 3 error |

The session states: `queued → preparing → running ⇄ waiting_approval → idle`, plus `parked` (a prompt waited too long and the turn's slot was freed; the prompt can still be answered), `interrupted` (the turn's process died; the session can go on), `capped` (a limit set on the host ended the turn), `stopped`, `failed` (with a stage) and `archived`.

An owner may send, answer, interrupt and stop. A collaborator may send and answer. A watcher only watches.

## 14. The conversation

Once the channel is open:

1. **Capabilities first.** Each end sends `capabilities` before anything else, and sends no call before it has the other end's. A message other than `close` that arrives first, or a second `capabilities`, closes the channel.
2. **Listing.** The desktop pages through `list_sessions` until a page has no `next_cursor`.
3. **Opening.** The desktop sends `open_session` with the last position it holds of the session. The host answers `opened`, then sends the events after that position up to `head`, then live events as they happen, each once and in order of position. If `resumed` is false, the desktop rebuilds the session from the events that follow.
4. **Commands.** The desktop sends `command`s with fresh IDs, and retries a command with the same ID and expiry when it doesn't know whether the first attempt arrived. The host answers `accepted`, `duplicate` or `rejected`, and every accepted command shows up for everyone watching as a `command_accepted` event.
5. **Closing.** `close_session` stops a session's events. `close` ends the conversation; the channel closes after it.

After a reconnect, the desktop opens a new channel and opens each session again from its last position.

## 15. What the relay sees

The claim is that the relay can't read or change what the ends say, not that it learns nothing. The relay sees:

- the bootstrap in full: both ends' version offers and minimums, the organisation ID, the host ID and the status of the reply;
- the type byte, size and timing of every channel message;
- whatever the link layer exposes to it (section 8).

It can't read records, forge them, or change, drop, repeat or reorder one without the channel failing. It can't downgrade the version: a changed bootstrap fails the handshake, and no version below either end's minimum is ever chosen. It can refuse service, forge a refusal (section 5.2), or replay handshake message 1 to no effect (section 6.2).

`snow` describes itself as unaudited. The crate pins it to an exact version; a new version is taken only after reading its changes.

## 16. Changing the protocol

- **The bootstrap layout never changes.** New bootstrap content goes in the extension blocks, and every byte of them stays bound by the prologue.
- **A new protocol version** may change anything above the bootstrap: the Noise suite, the record format, the schema. It gets the next unassigned number (or one from `8000` up for a hybrid post-quantum suite), and both ends keep speaking the old version for as long as the other end may need it. Raising the minimum retires old versions.
- **The schema grows within a version's rules.** A new field or variant takes a new number; a number is never reused or given another type or bit. A new field or variant that an old receiver may safely ignore is sent with the bit clear; one whose meaning an old receiver must not miss is sent with it set, so an old receiver denies it. A new optional feature gets a capability bit.
- **Enums.** A new value of an open enum is safe for old receivers by construction; a closed enum is extended only by a new protocol version.
