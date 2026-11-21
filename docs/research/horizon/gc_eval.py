import sys, torch, numpy as np
torch.backends.cudnn.enabled = False
sys.path.insert(0, sys.argv[1] + "/GeoCalib")
from geocalib import GeoCalib
S = sys.argv[1]
m = GeoCalib(weights=sys.argv[2] if len(sys.argv) > 2 else "pinhole").to("cuda")
out = open(f"{S}/gc_{sys.argv[2] if len(sys.argv)>2 else 'pinhole'}.tsv", "w")
for l in open(f"{S}/hough.tsv"):
    i, p, gt, h = l.rstrip("\n").split("\t")
    img = m.load_image(f"{S}/img/{i}.jpg").to("cuda")
    with torch.no_grad():
        r = m.calibrate(img, camera_model="pinhole" if len(sys.argv) < 3 else "simple_radial")
    roll, pitch = [float(x) for x in torch.rad2deg(r["gravity"].rp[0])]
    unc = float(torch.rad2deg(r["roll_uncertainty"][0])) if "roll_uncertainty" in r else -1
    out.write(f"{i}\t{gt}\t{roll}\t{pitch}\t{unc}\n")
