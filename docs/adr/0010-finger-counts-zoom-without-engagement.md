# Finger counts zoom without Engagement, and send keys only

Three fingers up with the thumb tucked into the palm zoom in (Ctrl + =); four fingers zoom out (Ctrl + -). They work from any hand in view, with control or not, through a new `counts:` section of the gesture file, alongside Spreads (ADR 0008). The chord fires once the Pose has been held 300 ms, then every 500 ms while it is held. It replaces the two-hand pinch Zoom planned in #75, whose motion was too close to a Spread's.

This is the second exception to ADR 0002. It's allowed for two reasons. Zooming only changes the view, so a stray step costs a keypress to undo. And the Poses don't happen by accident: in about 15k hand frames of earlier live use (sessions 2026-11-16), no hand held a lookalike (three or four fingers straight, thumb tip within 0.55 palm lengths of the ring knuckle) for more than 7 frames in a row, short of the 9 frames that 300 ms takes. The recorded take (`zoom_fingers`, 2026-11-30) was done low, below the Reach, so asking for Engagement first would have meant changing how it is naturally done. Like a Spread, a Count's binding is refused at parse time if it names a mouse button.

## Considered options

- One-hand gestures in `gestures:` (needs control): tried first. The take's hand never took control, so nothing fired.
- Two-hand pinch Zoom (#75): needs both hands, and its start looks like a Spread's (ADR 0008's `near` already pushed its start to 35 cm).

## Consequences

- Three and Four are read by thresholds, like Fist and Vee, not by nearest pose example (ADR 0006 is still unbuilt). Thumb tucked: tip under 0.55 palm lengths from the ring knuckle, untucked past 0.7 (take: tucked 0.25–0.54, open hands 0.85–1.16). Index, middle and ring reach past 1.55. The little finger past 1.55 is a Four, below it a Three, with a 0.07 gap either side before it switches (take: 1.67–1.81 against 1.07–1.48). The margin on the tucked thumb is thin (0.54 against 0.55 on entry), so a lazily tucked thumb may not count.
- A Three or Four beats a Vee: a Three's curled little finger and straight ring finger can average under the Vee's curled-finger line.
- One frame out of the Pose starts the hold over. The take had no such frame mid-hold.
- The hand with control can make a Count too. It goes on pointing while it does, since a Count isn't a one-hand gesture.
- Ctrl + = and Ctrl + - zoom the page in browsers and the canvas in Excalidraw. The cube world (terrain-app) zooms its camera on = and -. Kitty wants Ctrl + Shift + =, which waits on the program detector.
