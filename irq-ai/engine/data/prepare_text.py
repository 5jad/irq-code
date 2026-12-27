# Turns one file of Arabic Wikipedia (Hugging Face: wikimedia/wikipedia,
# 20231101.ar, a Parquet file) into plain text, one paragraph per line: the
# only step of training that is not IRQ, because IRQ does not read Parquet.
#
#   pip install pyarrow
#   curl -L -o ar4.parquet https://huggingface.co/datasets/wikimedia/wikipedia/resolve/main/20231101.ar/train-00004-of-00007.parquet
#   python3 prepare_text.py ar4.parquet ar.txt 12000000
#
# Kept: paragraphs of 80 to 1500 characters whose letters are mostly Arabic,
# with runs of white space made one space, up to the given number of bytes.
import re
import sys

import pyarrow.parquet as pq

source, target, limit = sys.argv[1], sys.argv[2], int(sys.argv[3])
arabic = re.compile(r"[\u0621-\u064A]")
written = 0
with open(target, "w", encoding="utf8") as out:
    for batch in pq.read_table(source, columns=["text"]).to_batches():
        for text in batch.column(0).to_pylist():
            for paragraph in text.split("\n"):
                paragraph = " ".join(paragraph.split())
                if not 80 <= len(paragraph) <= 1500:
                    continue
                if len(arabic.findall(paragraph)) < 0.7 * len(paragraph.replace(" ", "")):
                    continue
                out.write(paragraph + "\n")
                written += len(paragraph.encode())
            if written > limit:
                break
        if written > limit:
            break
print(written)
