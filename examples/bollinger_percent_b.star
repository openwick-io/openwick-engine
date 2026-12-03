# kind: indicator
# Bollinger %B: where price sits inside the bands (0 = lower, 1 = upper).
bb = bbands(close, param("length", 20), param("mult", 2.0))
pb = div(sub(close, bb["lower"]), sub(bb["upper"], bb["lower"]))
plot("%B", pb, color="#a78bfa", pane="new")
hline("Upper", 1.0, color="#f0616d", pane="new")
hline("Lower", 0.0, color="#22c55e", pane="new")
