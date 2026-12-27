# Mizan's first Arabic model

`mizan-ar.bin` (llama2.c format) and `mizan-ar-vocab.bin` (its tokenizer) were trained
entirely in IRQ by [`train.irq`](../train.irq), on one CPU core, in 1 hour 55 minutes.

| | |
| --- | --- |
| Parameters | 263,744: dimension 64, 4 layers, 4 heads, feed-forward 172, context 64 |
| Vocabulary | 1,024 tokens, learned from the text (`learn_vocab`: 110 characters, 655 merges) |
| Text | 12 MB of Arabic Wikipedia (one file of `wikimedia/wikipedia` 20231101.ar), 3.13 million tokens |
| Training | 9,000 steps of 4 × 64 tokens (2.3 million tokens), Adam, learning rate 0.002 |
| Loss | 6.93 at the start (a uniform guess), 3.4 on training windows at the end, 2.25 on the held-out last 1% |

```sh
irq run-project irq-ai/engine llm generate irq-ai/engine/models mizan-ar.bin mizan-ar-vocab.bin "ولد في" 64 0.6 0.9 3
```

It writes grammatical Arabic in the style of Wikipedia, most of all short biographies,
with invented facts: it has learned the language's form, not knowledge. It is the proof
that the whole path, from raw text to a model that writes, runs in IRQ.

To train it again (about two hours):

```sh
python3 data/prepare_text.py ar4.parquet ar.txt 12000000   # the one step outside IRQ
irq run-project irq-ai/engine train learn_vocab <dir> ar.txt vocab.bin 1500000 110 1024
irq run-project irq-ai/engine train encode_corpus <dir> ar.txt vocab.bin 1024 tokens.bin
IRQ_TIMEOUT_SECONDS=7100 irq run-project irq-ai/engine train fit <dir> tokens.bin model.bin 1024 64 4 4 172 64 4 9000 0.002 7 false
```
