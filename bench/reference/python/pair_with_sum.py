def pair_with_sum(xs, target):
    first_index = {}
    for j, x in enumerate(xs):
        need = target - x
        if need in first_index:
            return [first_index[need], j]
        first_index.setdefault(x, j)
    raise ValueError("NotFound")
