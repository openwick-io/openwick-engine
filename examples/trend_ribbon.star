# kind: indicator
# Fibonacci EMA ribbon: 8 / 13 / 21 / 34 / 55.
plot("EMA 8", ema(close, 8), color="#22c55e")
plot("EMA 13", ema(close, 13), color="#4ade80")
plot("EMA 21", ema(close, 21), color="#4f8cff")
plot("EMA 34", ema(close, 34), color="#a78bfa")
plot("EMA 55", ema(close, 55), color="#f5a524")
