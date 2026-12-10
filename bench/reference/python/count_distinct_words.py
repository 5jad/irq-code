def count_distinct_words(s):
    return len(set(w.lower() for w in s.split(" ") if w))
