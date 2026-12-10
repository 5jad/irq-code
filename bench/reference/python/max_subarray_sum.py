def max_subarray_sum(xs):
    if not xs:
        raise ValueError("EmptyList")
    best = current = xs[0]
    for x in xs[1:]:
        current = x if current < 0 else current + x
        best = max(best, current)
    return best
