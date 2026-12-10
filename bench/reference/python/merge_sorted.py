def merge_sorted(a, b):
    for xs in (a, b):
        if any(xs[i] > xs[i + 1] for i in range(len(xs) - 1)):
            raise ValueError("NotSorted")
    out, i, j = [], 0, 0
    while i < len(a) and j < len(b):
        if a[i] <= b[j]:
            out.append(a[i]); i += 1
        else:
            out.append(b[j]); j += 1
    return out + a[i:] + b[j:]
