# Relay protocol

How two ends talk end to end through a relay that forwards their bytes and can't read them. The crate [`crates/fleetify-relay-protocol`](../crates/fleetify-relay-protocol) implements it; this document describes every byte it puts on the wire.

Protocol version 1, link version 1.

## Contents

1. [Roles and layers](#1-roles-and-layers)
2. [Conventions](#2-conventions)
3. [Versions](#3-versions)
4. [Channel messages](#4-channel-messages)
5. [The bootstrap (frozen)](#5-the-bootstrap-frozen)
6. [The handshake](#6-the-handshake)
7. [Records and rekeying](#7-records-and-rekeying)
8. [Link layer](#8-link-layer)
9. [Fragmentation and multiplexing](#9-fragmentation-and-multiplexing)
10. [Coalescing and padding](#10-coalescing-and-padding)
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
| Link (per hop) | Ordered, acknowledged delivery of channel messages on each hop | section 8 (`link`) |
| Channel | The bootstrap, the Noise handshake, sealed records | sections 4 to 7 (`bootstrap`, `channel`) |
| Fragmentation and multiplexing | Messages cut into fragments; streams with credit and priority; the move to a new channel | section 9 (`mux`, `endpoint`) |
| Coalescing and padding | Records sent on a fixed tick, padded to size buckets | section 10 (`mux`, `endpoint`) |
| Schema | Messages about sessions | sections 11 to 14 (`codec`, `schema`, `peer`) |

The crate is pure: it holds no socket, task or clock. Callers move the bytes and pass the time in. For tests it also has an in-memory transport (`memory`) that loses, repeats, reorders and stalls frames, from a seed, so a run can be repeated.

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

Section 9.7 says how a new channel takes over from the old one on the same connection, and section 8.6 how the two share it.

## 8. Link layer

Each hop runs a *link*: one between the desktop and the relay, one between the relay and the host. Both sides of a hop run the same state machine, and the relay runs one per hop and forwards channel messages between them. The link turns a transport that may lose, repeat or reorder frames into what the channel needs (section 7.1): each channel message delivered exactly once, in order.

Everything in this section is in cleartext, and the relay reads it.

### 8.1 Transport

- **A frame is one transport message.** The transport keeps frame boundaries. A transport that carries a byte stream instead puts `u32be(len(frame))` before each frame.
- A frame is at most 65,647 bytes: the 30-byte header, a 16-byte trace ID, a 65-byte origin and a 65,536-byte channel message.
- This is link version 1. The sides of a hop agree on the link version when the transport connects, outside the frames; a later version is offered there beside this one.
- A fallback transport, such as HTTP streaming or long polling, carries the same frames under the same link.

### 8.2 Frames

The first byte is the frame's kind.

| Kind | Frame | Sequenced | Length |
|---|---|---|---|
| `01` | message | yes | 31 to 65,647 bytes |
| `02` | close | yes | 31 bytes |
| `03` | ack | no | 17 bytes |
| `04` | reset | no | 2 bytes |
| `05` | probe | no | 17 bytes |

Any other kind is malformed.

**Sequenced header** (message and close, 30 bytes):

| Offset | Size | Field | Rule |
|---|---|---|---|
| 0 | 1 | kind | `01` or `02` |
| 1 | 1 | flags | message: bit 0 trace ID, bit 1 origin, bits 2 to 7 zero. Close: `00` |
| 2 | 8 | seq | `u64be`: the frame's sequence number |
| 10 | 8 | ack | `u64be`: every frame below this number was received |
| 18 | 8 | limit | `u64be`: frames below this number are accepted; `ack` ≤ `limit` |
| 26 | 4 | channel | `u32be`: the channel ID |

**Message** (`01`), after the header:

| Size | Field | Present |
|---|---|---|
| 16 | trace ID | when flag bit 0 is set |
| 1 | origin_len `o`: 1 to 64 | when flag bit 1 is set |
| o | origin | when flag bit 1 is set |
| rest | the channel message (section 4): 1 to 65,536 bytes | always |

**Close** (`02`): the header, then `reason u8`.

| Reason | Meaning |
|---|---|
| `00` | done: the end retired the channel or ended the conversation |
| `01` | unreachable: the relay can't reach the other end; its hop went away or reset |
| `02` | refused: the relay won't carry the channel |
| `03` | failed: the channel failed at an end (a record that didn't open, a broken rule in section 9) |
| other | closed for a reason this version doesn't name |

**Ack** (`03`) and **probe** (`05`): `kind || ack u64be || limit u64be`, with `ack` ≤ `limit`. A probe asks for an ack back at once (section 8.4).

**Reset** (`04`): `04 || reason u8`.

| Reason | Meaning |
|---|---|
| `00` | closing: the side ends the link on purpose |
| `01` | overflow: the side's send queue was full |
| `02` | window exceeded: the other side sent a frame at or beyond the limit |
| `03` | malformed: the other side sent a malformed frame or broke a rule of the link |
| `04` | timeout: a frame went unacknowledged through every retransmission |
| other | reset for a reason this version doesn't name |

A frame is malformed, and resets the link with reason `03`, when it has bytes left over, a flag bit this version doesn't define (or any flag on a close), `ack` above `limit`, an origin of 0 bytes, a channel message that is empty or longer than 65,536 bytes, or a length above 65,647 bytes.

### 8.3 Sequence numbers, acknowledgements and the window

- **Numbering.** Each side numbers the sequenced frames it sends from 0, one by one, across all channels of the link. Numbers are 64 bits and never wrap.
- **Ack.** `ack` is the number of frames received in order: the next one expected. Every sequenced frame carries the sender's current `ack` and `limit`; an ack frame carries them alone.
- **Window.** `limit` is the first sequence number the receiver doesn't accept yet: the frames its caller has taken plus its window (64 frames by default). It never shrinks, and a sender keeps the highest `limit` it has seen, since an older one can arrive late.
- **Out of order.** A frame above `ack` and below `limit` is held until the gap before it fills, then delivered in order. A frame below `ack`, or one already held, is a repeat: it is discarded and answered with an ack at once.
- **Violations.** A frame at or above `limit` resets the link (reason `02`). An `ack` above the number of frames the side has sent resets it (reason `03`).
- **When acks go.** At once after a gap or a repeat; otherwise at most 20 ms (the default ack delay) after an in-order frame, unless a sequenced frame carries it sooner; and at once when the caller has taken half a window since the last `limit` sent.
- **Start.** Until the other side's first frame, a side may send one sequenced frame (as if `limit` were 1). Each side sends an ack as soon as the link starts, which opens the window.

### 8.4 Retransmission

- **Timer.** A frame not acknowledged within the retransmission timeout is sent again, byte for byte, but with the current `ack` and `limit`. The timeout doubles at each try, up to 30 s. After 10 retries the link resets (reason `04`).
- **Timeout.** It follows RFC 6298, from round trips measured only on frames sent once (Karn's rule): 1 s until the first measurement, then kept between 200 ms and 30 s.
- **Probe.** A side whose frames wait for a closed window, with nothing in flight, can't tell a slow receiver from a lost window update. After one timeout it sends a probe, then again with the same backoff; the receiver answers a probe with an ack at once.
- **Clock.** Every timer runs on the caller's clock. The link says when it next needs the time and acts when given it; it holds no timer of its own.

All three limits and timers above are each side's own choice; the values given are the defaults.

### 8.5 Bounded queues and resets

- **Send queue.** The frames waiting to be sent or acknowledged are bounded: 1,024 frames and 16 MiB of channel messages by default. A send beyond the bound resets the link (reason `01`). A caller checks the room first and holds back instead.
- **Receive side.** A side holds at most its window: out-of-order frames plus in-order frames its caller hasn't taken.
- **Never a silent drop.** A frame the link can't keep isn't dropped: every overflow, window breach, malformed frame and exhausted retransmission is a reset. A side that resets sends the reset frame, sends nothing more, and closes the transport; a sequenced frame that still arrives is answered with another reset. A side that receives a reset does the same without answering. Every channel on the link is gone with it, and the ends reconnect and open new channels (section 7.3).

### 8.6 Channels on a hop

- **IDs.** Several channels share a hop, each named by a channel ID on that hop. The desktop gives each channel it opens a new ID, never reused on that link. The relay picks the ID the same channel has on the host's hop. A re-handshake opens a new channel, with a new ID, beside the old one (section 9.7).
- **Close.** A close frame ends a channel: its sender sends nothing more on it, and drops what still arrives for it. An end sends `done` when it retires a channel or ends a conversation, and `failed` when the channel failed. The relay forwards a close to the other end and forgets the channel. When it can't reach the other end, it sends `unreachable` to the end that is still there, and `refused` for a channel it won't carry.
- **Order across channels.** The relay forwards the frames of one hop to the other in the order it got them, across all channels between the same two ends. The channel switch relies on it (section 9.7).

### 8.7 Trace ID and origin

- **Trace ID** (16 bytes): an opaque ID that follows one command across the desktop, the relay and the host, for tracing. An end puts it on the frame carrying the record in which the command starts (section 9.5). It says nothing about the command.
- **Origin** (1 to 64 bytes): the device a frame came from. Only the relay sets it, on the frames carrying a Hello that it forwards to the host. The host checks that the static key the handshake proves (section 6) belongs to that device. An end never sets it.
- Neither is authenticated, and the relay can change either. The origin is the relay's own claim, which the handshake checks.

### 8.8 Example

A message frame carrying the Hello of section 5.1 on channel 1, as the desktop's first frame: sequence number 0, nothing received yet (ack 0), a window of 64 (55 bytes):

```
01 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00 00
00 40 00 00 00 01 01 46 52 4c 59 00 01 01 00 01 05 6f 72 67 2d 31 06 68
6f 73 74 2d 31 00 00
```

The relay's ack of it, once its caller has taken the Hello: ack 1, limit 65 (17 bytes):

```
03 00 00 00 00 00 00 00 01 00 00 00 00 00 00 00 41
```

## 9. Fragmentation and multiplexing

Everything in this section and the next travels in the data of records (section 7.1), so the relay sees none of it.

### 9.1 Record data

```
data    = u16be(len(content)) || content || padding
content = frame || frame || …
```

- `content` is at most 65,516 bytes (65,518 less the length). `padding` is zero bytes, of any length (section 10.2).
- A length above what follows it, or a padding byte other than `00`, fails the channel.
- `content` is frames back to back, each starting with its type byte. It may be empty.

| Type | Frame | Length |
|---|---|---|
| `01` | fragment | a header of 8 to 13 bytes, then the payload |
| `02` | credit | 9 bytes |
| `03` | reset_stream | 6 bytes |
| `04` | stop_stream | 6 bytes |
| `05` | switch | 33 bytes |

Any other type fails the channel. "Fails the channel" in this section means the end closes it on the link with reason `failed` and ends the conversation.

### 9.2 Fragments

A schema message (section 13, at most 4 MiB) is sent as one or more fragments on a stream.

| Size | Field | Rule |
|---|---|---|
| 1 | type | `01` |
| 1 | flags | bit 0 `OPEN`, bit 1 `START`, bit 2 `FIN`; bits 3 to 7 zero |
| 4 | stream | `u32be`: the stream ID, in the sender's numbering |
| 1 | class | only with `OPEN`: `01` urgent, `02` interactive, `03` bulk |
| 4 | message_len | only with `START`: `u32be`, 1 to 4,194,304 |
| 2 | len | `u16be`: the payload's length |
| len | payload | the next bytes of the message |

- **A message** starts with a fragment that has `START` and its whole length, and continues with fragments that carry its next bytes. It is complete when the payloads add up to `message_len`. A payload that goes past that, a `START` inside a message, or a payload on a stream with no message started fails the channel.
- **One message at a time per stream.** Fragments of different streams interleave freely.
- **FIN** on the fragment that completes a message ends the stream after it. A *bare FIN* (`FIN`, perhaps with `OPEN`, no `START`, empty payload, between messages) ends the stream at once. That is the only empty fragment allowed, and a `FIN` anywhere else fails the channel.
- **Sizes.** A fragment's payload is at most 65,508 bytes. Senders cut at 16 KiB, so streams of one class take turns.

Example: the first fragment of a 300-byte message, carried whole, on a new urgent stream 1 (13 bytes, then the message):

```
01 03 00 00 00 01 01 00 00 01 2c 01 2c ‖ 300 bytes of message
```

### 9.3 Streams

- **Numbering.** Each end numbers the streams it sends on. Stream 0, the *control stream*, is open from the start. The others start at 1, and each new stream is opened by its first fragment, with `OPEN`, and has an ID above every earlier one. The two ends number separately: the desktop's stream 3 and the host's stream 3 are different streams. A stream carries one direction only.
- **The control stream** has class 0 (control). It is never opened with `OPEN`, and never ended, reset or stopped. **Each end's first message on it is its capabilities** (section 14). Until the other end's first control message is complete, a record from it may hold only fragments of its control stream; anything else fails the channel. A sender holds everything else back until its own first control message has gone out whole.
- **Live streams.** A sender has at most 32 streams live at once, the control stream included. A stream is live at the sender from when it opens until it has ended (FIN or reset sent, or stop received) and all its credit is back; at the receiver, from its `OPEN` until it has seen FIN or a reset and given back all credit. The rules of section 9.4 make the receiver's count never exceed the sender's. An `OPEN` that would make a 33rd live stream fails the channel.
- **Broken rules.** An `OPEN` naming stream 0, an ID not above every earlier one, or a class other than 1 to 3, a fragment on a stream that isn't open, and a fragment after FIN, each fail the channel.

### 9.4 Credit

- **Window.** Every stream, the control stream included, has a window of 262,144 bytes (256 KiB) of message.
- **The sender** keeps a credit per stream. It starts at the window, drops by a message's whole length when the message's first fragment goes, and rises with each credit frame. **A message may start when its length is at most the credit, or when the credit is the whole window** (nothing outstanding), so a message larger than the window goes alone. Once started, a message is sent to its end with no further credit.
- **The receiver** gives credit back as its caller takes messages: once a quarter of the window is owed, and at once when the stream holds nothing more, so a sender waiting to start a large message is never left hanging. On a reset or a stop it gives back everything at once.
- **Credit frame:** `02 || stream u32be || increment u32be`. `stream` is a stream of the end the frame goes to; `increment` is in bytes.
- **Broken rules.** A `START` that the sender's rule forbids (as the receiver sees it: something outstanding and the message longer than the room left), a credit of 0, credit for a stream that isn't live, and credit that would take the sender's count above the window, each fail the channel.
- **Memory.** A receiver holds at most the larger of the window and one message (4 MiB) per stream, for at most 32 streams per sender.

### 9.5 Priority

| Class | Byte | What travels in it by default |
|---|---|---|
| control | `00` | `capabilities`, `close` |
| urgent | `01` | `command` calls that stop, interrupt or answer; `command_result` replies; `state`, `command_accepted`, `prompt_opened` and `prompt_resolved` events |
| interactive | `02` | other calls (`list_sessions`, `open_session`, `close_session`, `command` with `send`); `error`, `opened` and `closed` replies; `notice` events; top-level variants this version doesn't know |
| bulk | `03` | `text`, `tool_call` and `tool_result` events, events this version doesn't know; `session_page` replies |

- **Sending.** Building a record, the sender puts credit and stream-end frames first, then fragments from the highest class that has one it may send. Streams of one class take turns, a fragment each. A lower class only fills room the higher ones leave.
- **Overtaking.** Credit is per stream, so an urgent stream keeps sending while a bulk stream waits for credit; and records are built only when the link has room for them (section 10.1), so an urgent fragment waits behind no more than the link's window of records already sealed.
- **Order.** Within a stream, messages keep their order. Between streams there is none. Events of one session can travel on streams of different classes, so a prompt overtakes the text before it; a receiver that needs the session's order uses the events' positions (section 13.6).
- **Receiving.** The receiver hands its caller the messages that are ready by class too, highest first, and within a class in the order they completed.
- **Trace IDs.** A record's link frame carries the trace ID of the first traced message that starts in the record.
- The table is the default: one stream per class. An end may open more streams of a class; the class is fixed when a stream opens.

### 9.6 Ending streams

- **reset_stream** (`03 || stream u32be || reason u8`): the sender abandons its own stream. The receiver drops the stream's message in progress and those its caller hasn't taken, gives back all the credit, and tells its caller.
- **stop_stream** (`04 || stream u32be || reason u8`): the receiver refuses the other end's stream. It drops what it holds and gives back the credit; until the sender ends the stream, it counts, gives back and drops whatever arrives on it. The sender drops its queue for the stream, tells its caller, and answers with a reset_stream carrying the same reason, unless it had ended the stream already, in which case it ignores the stop.
- **Reasons** belong to the callers; the protocol gives them no meaning.
- **Broken rules.** Either frame naming the control stream, a reset of a stream that isn't open or has ended, and a stop of a stream never opened, each fail the channel.

These are the only ways a message is dropped, and the other end always learns of it. Any other broken rule of this section fails the channel.

### 9.7 Switching to a new channel

**switch** (`05 || handshake_hash`, 33 bytes) names a channel by its handshake hash (section 6.2). It ends the content: nothing follows it in its record, and no record follows that record on its channel. A sender puts it only after its own first control message has gone out; one that arrives before the other end's first control message fails the channel.

When the desktop's channel is due for a re-handshake (section 7.3):

1. The desktop runs a bootstrap and a handshake on a new channel ID on the same hop, while the old channel carries on.
2. With the new channel open, the desktop's next record on the old channel ends with a switch naming the new channel's handshake hash. From then on it sends records on the new channel only, and still reads the old one.
3. The host reads the switch and takes the channel with that handshake hash, which it has just opened: it must reach the same desktop key with the same version. Its next record on the old channel ends with a switch naming the same hash. From then on it sends and reads on the new channel only, and forgets the old one.
4. The desktop reads the host's switch on the old channel. The old channel is done, and the desktop closes it on the link with reason `done`.

- **Nothing is lost or repeated.** The streams, their credit and their messages in progress carry on: the records before a switch and after it form one sequence.
- **The hash binds the switch** to the channel both ends opened. Channel IDs differ per hop, so they couldn't.
- **Order.** The relay's in-order forwarding (section 8.6) brings the other end's switch before any record of the new channel. A switch naming another hash, a record on the new channel before the other end's switch, or a record on the old channel after it, fails the conversation.
- **Reconnects** carry nothing over: a new link, a new channel, new streams, and the capabilities again (section 14).

## 10. Coalescing and padding

Streamed text arrives a few tokens at a time. Sent as it comes, each record's size and moment would trace the length of each piece of text. Two measures keep that from the relay: records go out only on a fixed tick, and each is padded to a size bucket.

### 10.1 The tick

- **Fixed tick.** An end builds and sends records only on a tick of its own clock: every 50 ms by default, at the multiples of the tick. What it wrote between two ticks goes out together at the next one, in as few records as fit; a record is filled before another starts.
- **Room.** On each tick, an end builds at most as many records as the link's window has room for (section 8.3), so records don't queue in the link where nothing can overtake them. The rest waits for the next tick, where priority (section 9.5) decides again.
- **Not records.** Bootstrap and handshake messages, closes and the link's own frames go when they are ready.
- The tick is each end's choice, and the caller drives it.

### 10.2 Padding

Record data (section 9.1) is padded with zero bytes to the smallest bucket that holds it. The default buckets are 256, 1,024, 4,096, 16,384 and 65,518 bytes of data, so a record on the wire is 274, 1,042, 4,114, 16,402 or 65,536 bytes long: 18 more than its data, for the type byte, the flags byte and the tag.

The buckets are the sender's choice. A receiver accepts padding of any length and checks only that every byte of it is zero.

Example: 40 bytes of content become 256 bytes of data:

```
00 28 ‖ 40 bytes of content ‖ 214 bytes of 00
```

### 10.3 What remains visible

The relay learns the bucket of each record and how many records each tick carries, not the size of any single piece inside them. It still sees on which ticks an end had something to send, how much a long transfer moves (as a count of full records), and which way the traffic goes. An end sends nothing on a tick with nothing to send; there is no cover traffic.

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

1. **Capabilities first.** Each end sends `capabilities` before anything else, as the first message on its control stream (section 9.3), and sends no call before it has the other end's. A message other than `close` that arrives first, or a second `capabilities`, closes the channel.
2. **Listing.** The desktop pages through `list_sessions` until a page has no `next_cursor`.
3. **Opening.** The desktop sends `open_session` with the last position it holds of the session. The host answers `opened`, then sends the events after that position up to `head`, then live events as they happen, each once and in order of position. If `resumed` is false, the desktop rebuilds the session from the events that follow.
4. **Commands.** The desktop sends `command`s with fresh IDs, and retries a command with the same ID and expiry when it doesn't know whether the first attempt arrived. The host answers `accepted`, `duplicate` or `rejected`, and every accepted command shows up for everyone watching as a `command_accepted` event.
5. **Closing.** `close_session` stops a session's events. `close` ends the conversation; the channel closes after it.

After a reconnect, the desktop opens a new channel and opens each session again from its last position.

## 15. What the relay sees

The claim is that the relay can't read or change what the ends say, not that it learns nothing. The relay sees:

- the bootstrap in full: both ends' version offers and minimums, the organisation ID, the host ID and the status of the reply;
- the type byte, size and timing of every channel message;
- the link's frames (section 8): sequence numbers, acknowledgements and windows, channel IDs, closes and resets, trace IDs, and the origins it stamps itself;
- the size bucket of each record and how many records each tick carries, and on which ticks an end had something to send (section 10).

It can't read records, forge them, or change, drop, repeat or reorder one without the channel failing. It can't downgrade the version: a changed bootstrap fails the handshake, and no version below either end's minimum is ever chosen. It can refuse service, forge a refusal (section 5.2), or replay handshake message 1 to no effect (section 6.2).

`snow` describes itself as unaudited. The crate pins it to an exact version; a new version is taken only after reading its changes.

## 16. Changing the protocol

- **The link has its own version** (section 8.1), agreed when the transport connects; a new one is offered beside the old one, so the bootstrap still reaches every end.
- **The frames inside records** (section 9), their flags, classes and limits, belong to the protocol version: a new frame type, flag or class, or another window, takes a new protocol version.
- **The bootstrap layout never changes.** New bootstrap content goes in the extension blocks, and every byte of them stays bound by the prologue.
- **A new protocol version** may change anything above the bootstrap: the Noise suite, the record format, the schema. It gets the next unassigned number (or one from `8000` up for a hybrid post-quantum suite), and both ends keep speaking the old version for as long as the other end may need it. Raising the minimum retires old versions.
- **The schema grows within a version's rules.** A new field or variant takes a new number; a number is never reused or given another type or bit. A new field or variant that an old receiver may safely ignore is sent with the bit clear; one whose meaning an old receiver must not miss is sent with it set, so an old receiver denies it. A new optional feature gets a capability bit.
- **Enums.** A new value of an open enum is safe for old receivers by construction; a closed enum is extended only by a new protocol version.
