def grade(score):
    if score > 100:
        raise ValueError("InvalidScore")
    for t, g in ((90, "A"), (80, "B"), (70, "C"), (60, "D")):
        if score >= t:
            return g
    return "F"
