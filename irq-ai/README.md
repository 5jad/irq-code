# IRQ AI

**The AI that proves its answers.** A chat site, Arabic first, written in IRQ with
irq-web. When an answer computes something (money, shares, dates, quantities), the model
must write an IRQ program for it. The site checks that program, runs it in a sandbox and
proves its contracts, then shows a **proof receipt** under the answer: the program, what
the checker said, the value it returned, and the contracts the solver proved.

```sh
irq web test irq-ai          # IRQ tests and tests.http.toml
irq web dev irq-ai           # http://127.0.0.1:8095
irq web build irq-ai irq-ai-bin
```

## How an answer is made

**Mizan first** ([`app/mizan/`](app/mizan/model.irq), stage 0 of
[the design](../docs/ai/mizan.md)): rules written in IRQ answer what they can read and
verify, with no model and no provider.

| A question that... | is answered by |
| --- | --- |
| computes (arithmetic, percentages, fractions, splits, zakat by the common rule) | an IRQ program the site checks, runs and proves; a split of a whole amount has a contract the solver proves for every input |
| converts units (length, mass, time, volume, temperature) | an IRQ program in exact decimals |
| asks about dates (days between, weekday) | an IRQ program |
| is IRQ code | the checker (its first errors and machine fixes), the prover (refuted contracts with their counterexamples) and a run of `answer()` |
| asks a fact in the memory | the `facts` and `sources` tables: each claim with its sources, a grade per source, and copies of one origin counted once |
| anything else | an honest "I have no verified answer", never a guess |

Questions about religion, health or law get a note saying where to turn. Only what
Mizan does not handle goes to a model, and only if one is configured:

1. The question is stored, and the last 20 messages go to the model with the
   [method](app/chat/model.irq) it answers by (`system_prompt`).
2. The model's words reach the browser as it writes them (`http_post_stream` into the
   conversation's event stream; only its owner may listen).
3. The first `irq` block of the answer is checked (`sandbox_check`). A program that does
   not check goes back to the model **once**, with the checker's diagnostics; the answer
   then shows the repaired program.
4. `answer()` runs in its own process (`sandbox_run`): an empty environment, no files, no
   network, capped time and memory. Its contracts go to the solver (`sandbox_verify`).
5. The answer and its receipt are stored together.

## The method

The [principles page](app/root/routes/principles.irq) (`/principles`) is the method the
assistant follows, and each line of it is something the code does:

| Principle | Source | In the code |
| --- | --- | --- |
| Verify first | Quran 49:6 | a number is accepted once its program has run (`prove`) |
| No word without knowledge | Quran 17:36 | the model is told to say it does not know rather than invent a source |
| The chain (isnad) | the method of hadith scholars | every computed answer carries its program, run and proof |
| Knowledge guards you | Imam Ali to Kumayl, Nahj al-Balagha | chats are their owner's only; model code cannot reach the server |
| No rulings | | for khums, zakat and inheritance it computes by the rule given, and says to ask one's marja |

## The engine

[`engine/llm.irq`](engine/llm.irq) runs Llama-architecture language models (the llama2.c
file format) in IRQ itself: the tokenizer, the transformer and sampling. It matches an
independent reference on a tiny model (`crates/irq-cli/tests/engine.rs`):

```sh
irq run engine/llm.irq generate <dir> model.bin tokenizer.bin "Once upon a time" 100 0.8 0.9 42
```

The arguments after the prompt are the number of positions, the temperature (0 takes the
most likely token), top-p and the seed. It is not yet connected to the chat.

[`engine/train.irq`](engine/train.irq) trains such a model in IRQ, from raw text: the
vocabulary, the tokens, and the weights by backpropagation and Adam.
[`engine/models/`](engine/models/README.md) holds the first one, a small Arabic model
trained on Arabic Wikipedia: it writes grammatical Arabic, with invented facts.
[`engine/memory.irq`](engine/memory.irq) puts an exact memory of the training text
beside it, weighed by a learned gate, and traces every copied span to its paragraph:
perplexity 24% lower on text near the training text, and 74% lower (65 to 17) on distant
text with a memory of 100 million tokens, without training ([the study](../docs/ai/mizan-small.md)).

## Settings

| Variable | What it is |
| --- | --- |
| `IRQ_AI_KEY` | The model's key, a secret (`[secrets]`). **Set it on the server only**, never in a file of the repository. Without it, Mizan alone answers. |
| `IRQ_AI_PROVIDER` | `deepseek` (the default), `gemini`, `openai`, `anthropic`, or `ollama` (a model on the same machine, at `127.0.0.1:11434`, which needs no key). |
| `IRQ_AI_MODEL` | Another model of that provider than the default. |
| `IRQ_BIN` | The `irq` program the sandbox runs, when it is not on `PATH`. `irq verify` needs `z3` on `PATH` to prove contracts; without it the receipt says so. |

Every provider is called with the same OpenAI-style chat request, at an address written in
[`app/chat/model.irq`](app/chat/model.irq) (`provider`), and only the hosts in
`[http] allow` can be reached.

## Limits

- An account sends at most 60 messages an hour (`hourly_limit`), and a message has at most
  4000 characters. The sandbox runs at most 4 programs at once.
- A model reply may take 120 seconds and 4 MiB (`[http]` in `irq.toml`).
- `irq web audit irq-ai` lists what to review: the public sign-up and sign-in forms, the
  secret, the calls to the model and the code that runs.

## Deploy

As [the site](../site/README.md): one binary behind Caddy (`behind_proxy = true`, port
8095), with the key in the systemd unit's environment (`Environment=IRQ_AI_KEY=...` in a
drop-in only root can read) and `irq` and `z3` installed for the receipts. See
[`docs/deploy.md`](../docs/deploy.md).

## Design

Lapis blue and gold, the colours of Babylon's glazed bricks; Noto Kufi Arabic for
headings (Kufic is named after Kufa) and Noto Naskh Arabic for reading, served from
`static/fonts/` (SIL Open Font License, `static/fonts/OFL.txt`), since pages load fonts
from the site only. The chat's side is night lapis in both themes; the receipt is a small
certificate with a gold seal.
