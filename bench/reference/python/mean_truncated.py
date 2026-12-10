def mean_truncated(xs):
    if not xs:
        raise ValueError("EmptyList")
    total = sum(xs)
    q = abs(total) // len(xs)
    return q if total >= 0 else -q
