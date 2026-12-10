def count_occurrences(s, part):
    if part == "":
        raise ValueError("EmptyPattern")
    count, start = 0, 0
    while True:
        i = s.find(part, start)
        if i < 0:
            return count
        count += 1
        start = i + len(part)
