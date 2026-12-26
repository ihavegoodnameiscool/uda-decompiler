# UDA desktop design review

## Reference and diagnosis

I opened a locally compiled Rust example in IDA Professional 9.4 on macOS
and compared its graph and text views with UDA's original 1360 × 860 layout.
IDA's distinguishing quality is its information hierarchy. The top strip
orients you in the binary, the left pane identifies names, the central pane
shows code and the lower pane provides supporting information.

| Original UDA problem | Change to test |
| --- | --- |
| A 58-point branded header gave Open the strongest emphasis after a file was already open. Three more rows pushed code to y=173. | Use compact grouped tools and one document tab row. Start the listing within 110 points of the top. |
| The same bright green meant action, selection, control transfer and symbol. | Use blue for selection and focus. Give labels, operands, numbers and secondary bytes distinct roles. |
| A fixed 248-point inspector repeated selection data and left little room for code. | Use a collapsible lower dock. Keep address and offset visible with the dock closed. |
| Symbol rows used 29 points each and hid namespaces while showing an address on every row. | Use a resizable list with qualified names, hover details and automatic position tracking. |
| Each instruction looked like another generic table row. | Use a continuous monospace text listing with address and byte gutters, actual symbol labels on separate lines, and selectable rows. |
| Jumping to a new section gave no sense of scale. | Show section spans proportional to file offsets, with a current-position marker, hover labels and navigation. |

## Scope and acceptance

Use the existing Rust analysis results. Label the symbol list accurately, keep
the file map honest about gaps and avoid presenting inferred functions or
control flow. Verify disassembly and hex at desktop and laptop sizes. Test
keyboard selection, navigation, bookmarks, resizing and opening a second
file. Keep the original CLI entry point working.

## Review results

- At 1360 × 860 the listing begins at y=95. The first labelled instruction
  begins at y=113. The main pane spans about 1039 points, up from 838.
- Compared the same local Rust sample at IDA's 1709 × 969 content size.
  UDA uses a linear listing, with no simulated graph or function analysis.
- Reviewed hex at 840 × 540 with eight bytes per row. Wider panes can fit
  sixteen. Both the byte and corresponding ASCII character show the selection.
- The first rendering pass clipped the third navigator tab. The panel now
  reserves its requested width. The desktop tests exercise panel resizing,
  collapse and reopening, selection, navigation, bookmarks and file changes.
