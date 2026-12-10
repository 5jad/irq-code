def balanced_brackets(s):
    closing = {")": "(", "]": "[", "}": "{"}
    stack = []
    for c in s:
        if c in "([{":
            stack.append(c)
        elif c in closing:
            if not stack or stack[-1] != closing[c]:
                return False
            stack.pop()
    return not stack
