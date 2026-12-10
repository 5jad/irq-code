def filter_prefix(xs, prefix):
    return [x for x in xs if x[: len(prefix)] == prefix]
