+++
title = "Capability negotiation and versioning"
weight = 110
+++

> Lumen Protocol v0, revision 28 (frozen snapshot). © Moonbase 2090 LLC. Licensed under CC-BY-4.0. Report security issues privately via GitHub private vulnerability reporting or security@lumenprotocol.org.

# Capability negotiation and versioning {#caps}

## Versions {#caps.version}

The protocol version is `major.minor`. A minor version adds optional features. A major version may break compatibility.

## Capabilities {#caps.list}

v0 defines the capabilities `images`, `tables`, `rgb-color`, `cell-spans`, `side-channel`, `hyperlinks`, `clipboard-write` and `notifications`. The `notifications` grant is the one that lets a sealed frame draw a terminal toast, or an OS notification when the user has enabled it ([Notifications](@/spec/v0/trust.md#trust.notifications)). An advertisement (including `LUMEN=0`) is only a hint. The terminal decides by its policy, and nothing is ever granted because of the advertisement alone.

## Track 0 features {#caps.track0-features}

Chart blocks and vector drawings are terminal features, not capabilities. They have no capability number, are never granted to a layer, and are not in the capability list above. They render as inert Track 0 content under [Vector drawing and charts](@/spec/v0/drawing.md).

- **Charts** are on by default. The policy key `charts = false` (default `true`, set only in the user's policy file, [Policy](#caps.policy)) shows every chart's alt text instead, and a chart from an unsigned producer on a possible SSH session always shows its alt text. A producer cannot query whether charts are drawn in this revision, so it MUST give every chart alt text that states its meaning ([Charts, the setting and the fallback](@/spec/v0/drawing.md#draw.charts-cap)).
- **Vector drawing** limits have stable names and are advertised with the values in force ([Limits and the capability query](@/spec/v0/drawing.md#draw.limits)). A producer asks with the query of the proposed vector drawing frame; a terminal that does not answer it does not draw vector frames, and the producer falls back to cells ([Vector drawing frame](@/spec/v0/drawing.md#draw.frame)).

## Grants {#caps.grants}

Capabilities are granted per sealed layer, at shell start, by local policy and chrome prompts. The default grant for a remote layer is text, tables and links.

## Clipboard write {#caps.clipboard}

`clipboard-write` requires a confirmation drawn by the terminal that shows the exact bytes. The confirmation covers one write or the layer. Track 0 can never write the clipboard. See [Clipboard](@/spec/v0/links-and-clipboard.md#clip.write).

## Policy file {#caps.policy}

Policy is read only from a user-owned file whose mode does not allow writes by group or others. It is never read from the current directory, the environment, frames or a remote host. A file that fails these checks is ignored, with a chrome notice, and the defaults apply. A system-wide file MAY exist only for the settings that this specification allows it to set (for example [hardened mode](@/spec/v0/hardened-mode.md#hardened.enable)).
