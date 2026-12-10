def hamming_distance(a, b):
    if len(a) != len(b):
        raise ValueError("LengthMismatch")
    return sum(1 for x, y in zip(a, b) if x != y)
