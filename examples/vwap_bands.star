# kind: indicator
# VWAP with standard-deviation bands.
v = vwap()
sd = stdev(close, param("length", 30))
k1 = param("inner", 1.0)
k2 = param("outer", 2.0)
plot("VWAP", v, color="#f5a524")
plot("Upper 1", add(v, mul(sd, k1)), color="#4f8cff")
plot("Lower 1", sub(v, mul(sd, k1)), color="#4f8cff")
plot("Upper 2", add(v, mul(sd, k2)), color="#8b95a7")
plot("Lower 2", sub(v, mul(sd, k2)), color="#8b95a7")
