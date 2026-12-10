def mode(xs):
    if not xs:
        raise ValueError("EmptyList")
    counts = {}
    for x in xs:
        counts[x] = counts.get(x, 0) + 1
    return min(counts, key=lambda v: (-counts[v], v))
