def arith_range(start, stop, step):
    if step == 0:
        raise ValueError("InvalidStep")
    out = []
    v = start
    while (step > 0 and v < stop) or (step < 0 and v > stop):
        out.append(v)
        if len(out) > 10000:
            raise ValueError("TooLong")
        v += step
    return out
