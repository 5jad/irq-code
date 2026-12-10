def longest_word(s):
    words = [w for w in s.split(" ") if w]
    return max(words, key=len) if words else ""
