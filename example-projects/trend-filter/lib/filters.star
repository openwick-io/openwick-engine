# Filters shared by strategies. Importing this file does no heavy work at the top level.

def ema_fast(series, n):
    return ema(series, n)

def trend_up(series, n):
    # One bool per bar: is the price above its n-bar average? (False during warm-up.)
    avg = sma(series, n)
    return [(not is_nan(avg[i])) and series[i] > avg[i] for i in range(len(series))]
