# Turns two lines and a filter into buy/close signals.
load("lib/filters.star", "trend_up")

def cross_signals(fast_line, slow_line, allowed):
    up = crossover(fast_line, slow_line)
    down = crossunder(fast_line, slow_line)
    for i in range(len(fast_line)):
        if up[i] and allowed[i]:
            signal(i, "buy", note="fast crossed above slow")
        elif down[i]:
            signal(i, "close", note="fast crossed below slow")

def default_filter(series):
    return trend_up(series, 100)
