def find_peak(xs):
    for i, x in enumerate(xs):
        left_ok = i == 0 or x > xs[i - 1]
        right_ok = i == len(xs) - 1 or x > xs[i + 1]
        if left_ok and right_ok:
            return i
    raise ValueError("NotFound")
