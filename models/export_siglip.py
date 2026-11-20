import torch, numpy as np
from transformers import AutoModel

m = AutoModel.from_pretrained("google/siglip2-base-patch16-512", torch_dtype=torch.float32).eval()
class Vision(torch.nn.Module):
    def __init__(s, m): super().__init__(); s.m = m
    def forward(s, pixel_values):
        e = s.m.get_image_features(pixel_values=pixel_values)
        e = getattr(e, "pooler_output", e)
        return torch.nn.functional.normalize(e, dim=-1)
v = Vision(m)
x = torch.randn(2, 3, 512, 512)
torch.onnx.export(v, (x,), "siglip2-base-512-vision.onnx", input_names=["pixel_values"], output_names=["embedding"],
                  dynamic_axes={"pixel_values": {0: "n"}, "embedding": {0: "n"}}, opset_version=17, dynamo=False)
ref = v(x).detach().numpy(); np.save("ref_in.npy", x.numpy()); np.save("ref_out.npy", ref)
print("exported; logit_scale", float(m.logit_scale.exp()), "bias", float(m.logit_bias))
