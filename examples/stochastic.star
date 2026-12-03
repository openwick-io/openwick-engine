# kind: indicator
# Stochastic oscillator %K / %D.
length = param("length", 14)
hh = highest(high, length)
ll = lowest(low, length)
k = mul(div(sub(close, ll), sub(hh, ll)), 100.0)
d = sma(k, param("smooth", 3))
plot("%K", k, color="#4f8cff", pane="new")
plot("%D", d, color="#f5a524", pane="new")
hline("Upper", 80.0, color="#f0616d", pane="new")
hline("Lower", 20.0, color="#22c55e", pane="new")
