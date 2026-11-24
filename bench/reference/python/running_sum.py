def running_sum(xs):
    out, total = [], 0
    for x in xs:
        total += x
        if not -(2**63) <= total <= 2**63 - 1:
            raise ValueError("Overflow")
        out.append(total)
    return out
