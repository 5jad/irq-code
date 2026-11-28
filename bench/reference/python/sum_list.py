def sum_list(xs):
    total = 0
    for x in xs:
        total += x
        if not -(2**63) <= total <= 2**63 - 1:
            raise ValueError("Overflow")
    return total
