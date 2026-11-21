exec(open("evaluate.py").read().split("def fit(")[0])
mixed = [(d, m) for d, m in stacks if 0 < y[m].sum() < len(m)]
rel = X_sig[:, 0]
for bonus in [0, 0.05, 0.1, 0.15, 0.25, 0.4]:
    for floor in [0.0, 0.6, 0.75]:
        hits, bad = [], []
        for d, m in mixed:
            pos = np.linspace(0, 1, len(m))
            s = rel[m] + bonus * pos
            s = np.where(rel[m] < floor, -9, s)  # never pick a frame far softer than the burst's best
            i = int(np.argmax(s)); hits.append(y[m][i]); bad.append(rel[m][i] < 0.6)
        print(f"  later-frame bonus {bonus:4}, sharpness floor {floor:4}: best = your pick {100*np.mean(hits):5.1f}%   chosen frame soft (<60%) {100*np.mean(bad):4.1f}%")
