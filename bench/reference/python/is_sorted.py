def is_sorted(xs):
    return all(a <= b for a, b in zip(xs, xs[1:]))
