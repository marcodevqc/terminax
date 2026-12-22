# M2-06 Jump Hosts

**Blocked by:** M2-04

- A Profile can name another Profile as its Jump Host; chains nest (A through B through C). The inner connection runs over a `direct-tcpip` channel of the outer one.
- Each hop does its own Known Host check and its own login, with prompts labelled by hop.
- Cycles are rejected when the Profile is saved.

## Acceptance
- In-process server test with two hops; a host-key change on the middle hop blocks the whole chain.
- Interop test through a real OpenSSH Jump Host (M2-07).
