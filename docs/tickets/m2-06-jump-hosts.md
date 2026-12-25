# M2-06 Jump Hosts

**Status:** done (2026-12-22)

**Blocked by:** M2-04

- A Profile can name another Profile as its Jump Host; chains nest (A through B through C). The inner connection runs over a `direct-tcpip` channel of the outer one.
- Each hop does its own Known Host check and its own login, with prompts labelled by hop.
- Cycles are rejected when the Profile is saved.

## Acceptance
- In-process server test with two hops; a host-key change on the middle hop blocks the whole chain.
- Interop test through a real OpenSSH Jump Host (M2-07).

## Notes
- Each hop is a Profile; the chain is followed from the destination through each `jump` and connected outermost first. Saving a Profile is refused if any chain would loop, name a missing Profile, or pass through more than 8 Jump Hosts; the Jump Host picker hides choices that would loop.
- Trust, changed-key and login failures name the hop they came from; prompts say which server asks.
- Trusting a new hop reconnects the whole chain, so a Jump Host with a one-time code asks for it again that once.
- The interop test through a real OpenSSH Jump Host is part of M2-07.
