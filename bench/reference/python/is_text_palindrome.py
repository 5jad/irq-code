def is_text_palindrome(s):
    kept = [c.lower() for c in s if "a" <= c <= "z" or "A" <= c <= "Z" or "0" <= c <= "9"]
    return kept == kept[::-1]
