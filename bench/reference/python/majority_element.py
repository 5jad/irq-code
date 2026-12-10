def majority_element(xs):
    candidate, count = None, 0
    for x in xs:
        if count == 0:
            candidate = x
        count += 1 if x == candidate else -1
    if xs and xs.count(candidate) * 2 > len(xs):
        return candidate
    raise ValueError("NoMajority")
