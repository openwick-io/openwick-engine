# kind: strategy
# A multi-file strategy: main.star wires two small libraries together.
load("lib/filters.star", "trend_up", fast="ema_fast")
load("lib/signals.star", "cross_signals")

fast_line = fast(close, param("fast", 12))
slow_line = ema(close, param("slow", 26))

plot("Fast EMA", fast_line, color="#4f8cff")
plot("Slow EMA", slow_line, color="#f5a524")

cross_signals(fast_line, slow_line, trend_up(close, 100))
print("bars:", len(close))
