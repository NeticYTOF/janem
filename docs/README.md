# janem docs

Read these in order. Every doc states what it owns, so nothing important lives
only in the code.

| doc | what it owns |
| --- | --- |
| [architecture.md](architecture.md) | the crate split, the boundary rule, data flow, threading, where state lives |
| [backend.md](backend.md) | the backend contract: `Command` in, `ClientEvent` out, lifecycle, error types |
| [gateway.md](gateway.md) | the Discord gateway: url, encoding, opcodes, identify, heartbeat, resume, close codes |
| [rest.md](rest.md) | the rest client: endpoints janem uses, request shapes, error mapping, retries |
| [rate-limits.md](rate-limits.md) | bucket accounting, the global limit, 429 handling, queues |
| [state.md](state.md) | the cache: what is held, what is evicted, how it is indexed, the on-disk store |
| [data-model.md](data-model.md) | the ids and structs janem passes around, and the Discord shapes they map to |
| [ui-spec.md](ui-spec.md) | layout, screens, states, components, colour and spacing tokens |
| [keys.md](keys.md) | the keymap file: its format, every binding, what is remappable and what is fixed |
| [parity.md](parity.md) | every feature the reference client has, one line each, with an honest status |
| [roadmap.md](roadmap.md) | what is done, what is next, and the order things land in |

`ui-spec.md` is written to be enough on its own: someone who has never seen the
code should be able to rebuild the interface from that file plus the backend
contract, without reading the backend implementation.
