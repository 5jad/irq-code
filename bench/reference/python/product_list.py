def product_list(xs):
    p = 1
    for x in xs:
        p *= x
        if not -(2**63) <= p < 2**63:
            raise ValueError("Overflow")
    return p
