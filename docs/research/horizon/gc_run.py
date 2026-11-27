# GeoCalib on a list of images: path, roll°, pitch°, roll uncertainty°, ms. Device: mps if present.
import sys, time, torch
from geocalib import GeoCalib
dev = "mps" if torch.backends.mps.is_available() else "cpu"
m = GeoCalib(weights="pinhole").to(dev)
out = open(sys.argv[2], "a")
done = {l.split("\t")[0] for l in open(sys.argv[2])} if len(sys.argv) > 2 else set()
for p in open(sys.argv[1]).read().split("\n"):
    if not p or p in done: continue
    try:
        img = m.load_image(p).to(dev)
        t0 = time.time()
        with torch.no_grad():
            r = m.calibrate(img, camera_model="pinhole")
        ms = (time.time() - t0) * 1000
        roll, pitch = [float(x) for x in torch.rad2deg(r["gravity"].rp[0])]
        unc = float(torch.rad2deg(r["roll_uncertainty"][0])) if "roll_uncertainty" in r else -1
        out.write(f"{p}\t{roll:.4f}\t{pitch:.4f}\t{unc:.4f}\t{ms:.0f}\n"); out.flush()
    except Exception as e:
        print(p, e, file=sys.stderr)
