# kind: indicator
# RSI with a smoothed signal line and configurable zones.
r = rsi(close, param("length", 14))
smooth = sma(r, param("smooth", 5))
plot("RSI", r, color="#a78bfa", pane="new")
plot("Signal", smooth, color="#f5a524", pane="new")
hline("Overbought", param("overbought", 70.0), color="#f0616d", pane="new")
hline("Midline", 50.0, color="#8b95a7", pane="new")
hline("Oversold", param("oversold", 30.0), color="#22c55e", pane="new")
