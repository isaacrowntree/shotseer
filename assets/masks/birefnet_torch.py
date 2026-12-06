"""BiRefNet (Swin-L, the birefnet-portrait configuration) in PyTorch, for inference only.

Used for the Apple-silicon GPU route (PyTorch MPS, clean_backdrop.segment). The ONNX model the
CPU and CUDA routes run was exported from this network; the weights here are the same checkpoint
(BiRefNet-portrait-epoch_150, ZhengPeng7/BiRefNet-portrait on Hugging Face), identical tensor for
tensor where the ONNX file keeps their names.

Trimmed from the model code published with those weights (birefnet.py at revision
b6561965a70070d9143fd9e558f6ca3c481510db of huggingface.co/ZhengPeng7/BiRefNet-portrait):
only the modules this configuration builds, without training branches, and without the
transformers, timm, einops and kornia dependencies. Module names are kept, so the published
state dict loads strictly.

BiRefNet: Copyright (c) 2024 ZhengPeng, MIT License (https://github.com/ZhengPeng7/BiRefNet).
Swin Transformer: Copyright (c) 2021 Microsoft, MIT License.
"""

import torch
import torch.nn as nn
import torch.nn.functional as F
from torchvision.ops import deform_conv2d

# ── Swin Transformer v1 (Large: embed 192, depths 2/2/18/2, heads 6/12/24/48, window 12) ──


class Mlp(nn.Module):
    def __init__(self, in_features, hidden_features):
        super().__init__()
        self.fc1 = nn.Linear(in_features, hidden_features)
        self.act = nn.GELU()
        self.fc2 = nn.Linear(hidden_features, in_features)

    def forward(self, x):
        return self.fc2(self.act(self.fc1(x)))


def window_partition(x, ws):
    B, H, W, C = x.shape
    x = x.view(B, H // ws, ws, W // ws, ws, C)
    return x.permute(0, 1, 3, 2, 4, 5).contiguous().view(-1, ws, ws, C)


def window_reverse(windows, ws, H, W):
    B = int(windows.shape[0] / (H * W / ws / ws))
    x = windows.view(B, H // ws, W // ws, ws, ws, -1)
    return x.permute(0, 1, 3, 2, 4, 5).contiguous().view(B, H, W, -1)


class WindowAttention(nn.Module):
    def __init__(self, dim, window_size, num_heads):
        super().__init__()
        self.window_size = window_size
        self.num_heads = num_heads
        self.scale = (dim // num_heads) ** -0.5
        self.relative_position_bias_table = nn.Parameter(
            torch.zeros((2 * window_size - 1) * (2 * window_size - 1), num_heads))
        coords = torch.stack(torch.meshgrid([torch.arange(window_size), torch.arange(window_size)], indexing="ij"))
        flat = torch.flatten(coords, 1)
        rel = (flat[:, :, None] - flat[:, None, :]).permute(1, 2, 0).contiguous()
        rel[:, :, 0] += window_size - 1
        rel[:, :, 1] += window_size - 1
        rel[:, :, 0] *= 2 * window_size - 1
        self.register_buffer("relative_position_index", rel.sum(-1))
        self.qkv = nn.Linear(dim, dim * 3)
        self.proj = nn.Linear(dim, dim)

    def forward(self, x, mask=None):
        B_, N, C = x.shape
        qkv = self.qkv(x).reshape(B_, N, 3, self.num_heads, C // self.num_heads).permute(2, 0, 3, 1, 4)
        q, k, v = qkv[0], qkv[1], qkv[2]
        attn = (q * self.scale) @ k.transpose(-2, -1)
        n = self.window_size * self.window_size
        bias = self.relative_position_bias_table[self.relative_position_index.view(-1)].view(n, n, -1)
        attn = attn + bias.permute(2, 0, 1).contiguous().unsqueeze(0)
        if mask is not None:
            nW = mask.shape[0]
            attn = attn.view(B_ // nW, nW, self.num_heads, N, N) + mask.unsqueeze(1).unsqueeze(0)
            attn = attn.view(-1, self.num_heads, N, N)
        attn = attn.softmax(dim=-1)
        return self.proj((attn @ v).transpose(1, 2).reshape(B_, N, C))


class SwinTransformerBlock(nn.Module):
    def __init__(self, dim, num_heads, window_size, shift_size):
        super().__init__()
        self.window_size = window_size
        self.shift_size = shift_size
        self.norm1 = nn.LayerNorm(dim)
        self.attn = WindowAttention(dim, window_size, num_heads)
        self.norm2 = nn.LayerNorm(dim)
        self.mlp = Mlp(dim, int(dim * 4.0))
        self.H = self.W = None

    def forward(self, x, mask_matrix):
        B, L, C = x.shape
        H, W, ws = self.H, self.W, self.window_size
        shortcut = x
        x = self.norm1(x).view(B, H, W, C)
        pad_r = (ws - W % ws) % ws
        pad_b = (ws - H % ws) % ws
        x = F.pad(x, (0, 0, 0, pad_r, 0, pad_b))
        _, Hp, Wp, _ = x.shape
        if self.shift_size > 0:
            x = torch.roll(x, shifts=(-self.shift_size, -self.shift_size), dims=(1, 2))
            mask = mask_matrix
        else:
            mask = None
        windows = window_partition(x, ws).view(-1, ws * ws, C)
        windows = self.attn(windows, mask=mask).view(-1, ws, ws, C)
        x = window_reverse(windows, ws, Hp, Wp)
        if self.shift_size > 0:
            x = torch.roll(x, shifts=(self.shift_size, self.shift_size), dims=(1, 2))
        if pad_r > 0 or pad_b > 0:
            x = x[:, :H, :W, :].contiguous()
        x = shortcut + x.view(B, H * W, C)
        return x + self.mlp(self.norm2(x))


class PatchMerging(nn.Module):
    def __init__(self, dim):
        super().__init__()
        self.reduction = nn.Linear(4 * dim, 2 * dim, bias=False)
        self.norm = nn.LayerNorm(4 * dim)

    def forward(self, x, H, W):
        B, L, C = x.shape
        x = x.view(B, H, W, C)
        if (H % 2 == 1) or (W % 2 == 1):
            x = F.pad(x, (0, 0, 0, W % 2, 0, H % 2))
        x = torch.cat([x[:, 0::2, 0::2, :], x[:, 1::2, 0::2, :], x[:, 0::2, 1::2, :], x[:, 1::2, 1::2, :]], -1)
        return self.reduction(self.norm(x.view(B, -1, 4 * C)))


class BasicLayer(nn.Module):
    def __init__(self, dim, depth, num_heads, window_size, downsample):
        super().__init__()
        self.window_size = window_size
        self.shift_size = window_size // 2
        self.blocks = nn.ModuleList([
            SwinTransformerBlock(dim, num_heads, window_size, 0 if i % 2 == 0 else window_size // 2)
            for i in range(depth)])
        self.downsample = PatchMerging(dim) if downsample else None

    def forward(self, x, H, W):
        ws, ss = self.window_size, self.shift_size
        Hp = -(-H // ws) * ws
        Wp = -(-W // ws) * ws
        img_mask = torch.zeros((1, Hp, Wp, 1), device=x.device)
        cnt = 0
        for h in (slice(0, -ws), slice(-ws, -ss), slice(-ss, None)):
            for w in (slice(0, -ws), slice(-ws, -ss), slice(-ss, None)):
                img_mask[:, h, w, :] = cnt
                cnt += 1
        mw = window_partition(img_mask, ws).view(-1, ws * ws)
        attn_mask = mw.unsqueeze(1) - mw.unsqueeze(2)
        attn_mask = attn_mask.masked_fill(attn_mask != 0, -100.0).masked_fill(attn_mask == 0, 0.0).to(x.dtype)
        for blk in self.blocks:
            blk.H, blk.W = H, W
            x = blk(x, attn_mask)
        if self.downsample is not None:
            return x, H, W, self.downsample(x, H, W), (H + 1) // 2, (W + 1) // 2
        return x, H, W, x, H, W


class PatchEmbed(nn.Module):
    def __init__(self, patch_size=4, in_channels=3, embed_dim=96):
        super().__init__()
        self.patch_size = patch_size
        self.embed_dim = embed_dim
        self.proj = nn.Conv2d(in_channels, embed_dim, kernel_size=patch_size, stride=patch_size)
        self.norm = nn.LayerNorm(embed_dim)

    def forward(self, x):
        _, _, H, W = x.size()
        p = self.patch_size
        if W % p:
            x = F.pad(x, (0, p - W % p))
        if H % p:
            x = F.pad(x, (0, 0, 0, p - H % p))
        x = self.proj(x)
        Wh, Ww = x.size(2), x.size(3)
        x = self.norm(x.flatten(2).transpose(1, 2))
        return x.transpose(1, 2).view(-1, self.embed_dim, Wh, Ww)


class SwinTransformer(nn.Module):
    def __init__(self, embed_dim=192, depths=(2, 2, 18, 2), num_heads=(6, 12, 24, 48), window_size=12):
        super().__init__()
        self.num_layers = len(depths)
        self.patch_embed = PatchEmbed(4, 3, embed_dim)
        self.layers = nn.ModuleList([
            BasicLayer(int(embed_dim * 2 ** i), depths[i], num_heads[i], window_size, i < self.num_layers - 1)
            for i in range(self.num_layers)])
        self.num_features = [int(embed_dim * 2 ** i) for i in range(self.num_layers)]
        for i in range(self.num_layers):
            self.add_module(f"norm{i}", nn.LayerNorm(self.num_features[i]))

    def forward(self, x):
        x = self.patch_embed(x)
        Wh, Ww = x.size(2), x.size(3)
        outs = []
        x = x.flatten(2).transpose(1, 2)
        for i, layer in enumerate(self.layers):
            x_out, H, W, x, Wh, Ww = layer(x, Wh, Ww)
            x_out = getattr(self, f"norm{i}")(x_out)
            outs.append(x_out.view(-1, H, W, self.num_features[i]).permute(0, 3, 1, 2).contiguous())
        return tuple(outs)


# ── Decoder ──


class DeformableConv2d(nn.Module):
    def __init__(self, in_channels, out_channels, kernel_size=3, stride=1, padding=1, bias=False):
        super().__init__()
        k = (kernel_size, kernel_size)
        self.stride = (stride, stride)
        self.padding = padding
        self.offset_conv = nn.Conv2d(in_channels, 2 * k[0] * k[1], k, stride, padding, bias=True)
        self.modulator_conv = nn.Conv2d(in_channels, k[0] * k[1], k, stride, padding, bias=True)
        self.regular_conv = nn.Conv2d(in_channels, out_channels, k, stride, padding, bias=bias)

    def forward(self, x):
        offset = self.offset_conv(x)
        modulator = 2.0 * torch.sigmoid(self.modulator_conv(x))
        return deform_conv2d(input=x, offset=offset, weight=self.regular_conv.weight,
                             bias=self.regular_conv.bias, padding=self.padding, mask=modulator,
                             stride=self.stride)


class _ASPPModuleDeformable(nn.Module):
    def __init__(self, in_channels, planes, kernel_size, padding):
        super().__init__()
        self.atrous_conv = DeformableConv2d(in_channels, planes, kernel_size=kernel_size, stride=1,
                                            padding=padding, bias=False)
        self.bn = nn.BatchNorm2d(planes)
        self.relu = nn.ReLU(inplace=True)

    def forward(self, x):
        return self.relu(self.bn(self.atrous_conv(x)))


class ASPPDeformable(nn.Module):
    def __init__(self, in_channels, parallel_block_sizes=(1, 3, 7)):
        super().__init__()
        planes = 256
        self.aspp1 = _ASPPModuleDeformable(in_channels, planes, 1, padding=0)
        self.aspp_deforms = nn.ModuleList([
            _ASPPModuleDeformable(in_channels, planes, s, padding=int(s // 2)) for s in parallel_block_sizes])
        self.global_avg_pool = nn.Sequential(nn.AdaptiveAvgPool2d((1, 1)),
                                             nn.Conv2d(in_channels, planes, 1, stride=1, bias=False),
                                             nn.BatchNorm2d(planes), nn.ReLU(inplace=True))
        self.conv1 = nn.Conv2d(planes * (2 + len(parallel_block_sizes)), in_channels, 1, bias=False)
        self.bn1 = nn.BatchNorm2d(in_channels)
        self.relu = nn.ReLU(inplace=True)

    def forward(self, x):
        x1 = self.aspp1(x)
        xs = [m(x) for m in self.aspp_deforms]
        x5 = F.interpolate(self.global_avg_pool(x), size=x1.size()[2:], mode="bilinear", align_corners=True)
        return self.relu(self.bn1(self.conv1(torch.cat((x1, *xs, x5), dim=1))))


class BasicDecBlk(nn.Module):
    def __init__(self, in_channels, out_channels, inter_channels=64):
        super().__init__()
        self.conv_in = nn.Conv2d(in_channels, inter_channels, 3, 1, padding=1)
        self.relu_in = nn.ReLU(inplace=True)
        self.dec_att = ASPPDeformable(in_channels=inter_channels)
        self.conv_out = nn.Conv2d(inter_channels, out_channels, 3, 1, padding=1)
        self.bn_in = nn.BatchNorm2d(inter_channels)
        self.bn_out = nn.BatchNorm2d(out_channels)

    def forward(self, x):
        x = self.relu_in(self.bn_in(self.conv_in(x)))
        return self.bn_out(self.conv_out(self.dec_att(x)))


class BasicLatBlk(nn.Module):
    def __init__(self, in_channels, out_channels):
        super().__init__()
        self.conv = nn.Conv2d(in_channels, out_channels, 1, 1, 0)

    def forward(self, x):
        return self.conv(x)


class SimpleConvs(nn.Module):
    def __init__(self, in_channels, out_channels, inter_channels=64):
        super().__init__()
        self.conv1 = nn.Conv2d(in_channels, inter_channels, 3, 1, 1)
        self.conv_out = nn.Conv2d(inter_channels, out_channels, 3, 1, 1)

    def forward(self, x):
        return self.conv_out(self.conv1(x))


def image2patches(image, patch_ref):
    """einops 'b c (hg h) (wg w) -> b (c hg wg) h w' with the grid from patch_ref's size."""
    B, C, H, W = image.shape
    hg, wg = H // patch_ref.shape[-2], W // patch_ref.shape[-1]
    h, w = H // hg, W // wg
    x = image.view(B, C, hg, h, wg, w).permute(0, 1, 2, 4, 3, 5)
    return x.reshape(B, C * hg * wg, h, w)


def _up(x, ref):
    return F.interpolate(x, size=ref.shape[2:], mode="bilinear", align_corners=True)


class Decoder(nn.Module):
    def __init__(self, channels):
        super().__init__()
        self.ipt_blk5 = SimpleConvs(2 ** 10 * 3, channels[0] // 8)
        self.ipt_blk4 = SimpleConvs(2 ** 8 * 3, channels[0] // 8)
        self.ipt_blk3 = SimpleConvs(2 ** 6 * 3, channels[1] // 8)
        self.ipt_blk2 = SimpleConvs(2 ** 4 * 3, channels[2] // 8)
        self.ipt_blk1 = SimpleConvs(2 ** 0 * 3, channels[3] // 8)
        self.decoder_block4 = BasicDecBlk(channels[0] + channels[0] // 8, channels[1])
        self.decoder_block3 = BasicDecBlk(channels[1] + channels[0] // 8, channels[2])
        self.decoder_block2 = BasicDecBlk(channels[2] + channels[1] // 8, channels[3])
        self.decoder_block1 = BasicDecBlk(channels[3] + channels[2] // 8, channels[3] // 2)
        self.conv_out1 = nn.Sequential(nn.Conv2d(channels[3] // 2 + channels[3] // 8, 1, 1, 1, 0))
        self.lateral_block4 = BasicLatBlk(channels[1], channels[1])
        self.lateral_block3 = BasicLatBlk(channels[2], channels[2])
        self.lateral_block2 = BasicLatBlk(channels[3], channels[3])
        # Training-only heads: kept so the published state dict loads strictly; unused here.
        self.conv_ms_spvn_4 = nn.Conv2d(channels[1], 1, 1, 1, 0)
        self.conv_ms_spvn_3 = nn.Conv2d(channels[2], 1, 1, 1, 0)
        self.conv_ms_spvn_2 = nn.Conv2d(channels[3], 1, 1, 1, 0)
        n = 16
        for i, c in ((4, channels[1]), (3, channels[2]), (2, channels[3])):
            setattr(self, f"gdt_convs_{i}", nn.Sequential(nn.Conv2d(c, n, 3, 1, 1), nn.BatchNorm2d(n),
                                                          nn.ReLU(inplace=True)))
            setattr(self, f"gdt_convs_pred_{i}", nn.Sequential(nn.Conv2d(n, 1, 1, 1, 0)))
            setattr(self, f"gdt_convs_attn_{i}", nn.Sequential(nn.Conv2d(n, 1, 1, 1, 0)))

    def forward(self, x, x1, x2, x3, x4):
        x4 = torch.cat((x4, self.ipt_blk5(_up(image2patches(x, x4), x4))), 1)
        p4 = self.decoder_block4(x4)
        p4 = p4 * self.gdt_convs_attn_4(self.gdt_convs_4(p4)).sigmoid()
        _p3 = _up(p4, x3) + self.lateral_block4(x3)

        _p3 = torch.cat((_p3, self.ipt_blk4(_up(image2patches(x, _p3), x3))), 1)
        p3 = self.decoder_block3(_p3)
        p3 = p3 * self.gdt_convs_attn_3(self.gdt_convs_3(p3)).sigmoid()
        _p2 = _up(p3, x2) + self.lateral_block3(x2)

        _p2 = torch.cat((_p2, self.ipt_blk3(_up(image2patches(x, _p2), x2))), 1)
        p2 = self.decoder_block2(_p2)
        p2 = p2 * self.gdt_convs_attn_2(self.gdt_convs_2(p2)).sigmoid()
        _p1 = _up(p2, x1) + self.lateral_block2(x1)

        _p1 = torch.cat((_p1, self.ipt_blk2(_up(image2patches(x, _p1), x1))), 1)
        _p1 = _up(self.decoder_block1(_p1), x)
        _p1 = torch.cat((_p1, self.ipt_blk1(_up(image2patches(x, _p1), x))), 1)
        return self.conv_out1(_p1)


class BiRefNet(nn.Module):
    """forward(x: (B, 3, 1024, 1024) normalised RGB) -> logits (B, 1, 1024, 1024)."""

    LATERAL = [1536 * 2, 768 * 2, 384 * 2, 192 * 2]  # Swin-L stages, doubled by the 'cat' multi-scale input
    CXT = [384, 768, 1536]  # x1, x2, x3 (after the cat) resized onto x4

    def __init__(self):
        super().__init__()
        self.bb = SwinTransformer()
        ch = self.LATERAL
        self.squeeze_module = nn.Sequential(BasicDecBlk(ch[0] + sum(self.CXT), ch[0]))
        self.decoder = Decoder(ch)

    def forward(self, x):
        x1, x2, x3, x4 = self.bb(x)
        _, _, H, W = x.shape
        y1, y2, y3, y4 = self.bb(F.interpolate(x, size=(H // 2, W // 2), mode="bilinear", align_corners=True))
        x1 = torch.cat([x1, _up(y1, x1)], dim=1)
        x2 = torch.cat([x2, _up(y2, x2)], dim=1)
        x3 = torch.cat([x3, _up(y3, x3)], dim=1)
        x4 = torch.cat([x4, _up(y4, x4)], dim=1)
        x4 = torch.cat((_up(x1, x4), _up(x2, x4), _up(x3, x4), x4), dim=1)
        x4 = self.squeeze_module(x4)
        return self.decoder(x, x1, x2, x3, x4)
