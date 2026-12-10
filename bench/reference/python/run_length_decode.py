def run_length_decode(s):
    pairs = []
    i = 0
    while i < len(s):
        j = i
        while j < len(s) and "0" <= s[j] <= "9":
            j += 1
        if j == i or s[i] == "0" or j == len(s):
            raise ValueError("InvalidFormat")
        pairs.append((int(s[i:j]), s[j]))
        i = j + 1
    if sum(n for n, _ in pairs) > 10000:
        raise ValueError("TooLong")
    return "".join(c * n for n, c in pairs)
