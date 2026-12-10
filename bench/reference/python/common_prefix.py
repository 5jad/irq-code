def common_prefix(xs):
    if not xs:
        return ""
    shortest = min(xs, key=len)
    for i, c in enumerate(shortest):
        if any(x[i] != c for x in xs):
            return shortest[:i]
    return shortest
