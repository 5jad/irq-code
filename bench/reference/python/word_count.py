def word_count(s):
    count = 0
    inside = False
    for c in s:
        if c != " " and not inside:
            count += 1
        inside = c != " "
    return count
