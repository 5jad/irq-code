def chunk_sums(xs, size):
    if size == 0:
        raise ValueError("InvalidSize")
    out = []
    for start in range(0, len(xs), size):
        total = 0
        for x in xs[start:start + size]:
            total += x
            if not -(2**63) <= total < 2**63:
                raise ValueError("Overflow")
        out.append(total)
    return out
