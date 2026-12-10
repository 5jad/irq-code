def capitalize_words(s):
    return " ".join(w[0].upper() + w[1:] if w else w for w in s.split(" "))
