# terrain

Hands seen by a webcam drive things on screen: 3D objects in the app, and the real desktop's pointer, buttons and windows.

## Language

### Hands

**Pose**:
The shape a hand is in during one frame: Open, Pinch, Fist, One, Vee, Three or Four. A Pose is only the shape, the same whichever way the hand faces and whichever hand it is; each world decides what it does (the cube world grabs with both Pinch and Fist, the desktop drags windows with a Fist).
_Avoid_: Grip, hand shape

**Vee**:
The pose with the index and middle fingers extended and the others curled. It is also the "two" of any finger count.
_Avoid_: Two-finger, Two, peace sign

**Finger count**:
The poses One (index finger), Vee, Three (index, middle, ring) and Four (all but the thumb), held up to pick something by number. Three and Four count only with the thumb tucked into the palm, so an open hand is never a Four.
_Avoid_: Number pose, digits

**Pose example**:
One recorded frame of a hand labelled with the Pose it was held in. A hand's Pose is the label of the examples it is closest to.
_Avoid_: Sample, training data, template

**Gesture**:
A recognized pattern of poses and movement over time, such as a Tap, Drag or LongPress.
_Avoid_: Command, motion

**Flick**:
A pinch, fist or Vee moved quickly in one direction (left, right, up, down), however long it was held still first, as opposed to the slower move of a Drag or a Vee's scroll. Pinch and fist flicks send herdr's key chords; a Vee flick left undoes, right redoes.
_Avoid_: Swipe

**Spread**:
Two hands brought together, then spread apart quickly. It needs no Engagement, since two hands meeting in front of the chest don't happen at the keyboard, and so it can only send a key chord, never a click (ADR 0008). An open-hand Spread toggles full screen; a Spread of two Vees toggles dictation (Omarchy's voxtype, Super+Ctrl+X).
_Avoid_: Expand, zoom out

**Wave**:
An engaged open hand swept side to side, turning back several times in about a second. Wave sends Escape.
_Avoid_: Shake, swipe

**Bump**:
Two fists brought together. Like a Spread, it needs no Engagement and sends only a key chord. Bump takes a screenshot.
_Avoid_: Fist bump, punch, knock

**Zoom**:
A Three (zoom in, Ctrl + =) or a Four (zoom out, Ctrl + -) with the thumb tucked into the palm, held by any hand, engaged or not: one step once held 300 ms, then one every 500 ms (ADR 0010). Browsers zoom the page, Excalidraw and the cube world their view. Replaced the two-hand pinch Zoom (#75), too like a Spread.
_Avoid_: Pinch zoom, Stretch (in the desktop)

**Engagement**:
Whether a hand has control. A hand gains it by being raised open into the reach and loses it by being lowered. Engagement is not a gesture and can't be rebound.
_Avoid_: Control mode, activation

**Reach**:
The part of the camera's view that an engaged hand sweeps to cover the whole screen.

### Desktop

**Action**:
What the desktop receives: point, press, release or scroll.
_Avoid_: Input event, command

**Binding**:
A gesture paired with the action it causes.
_Avoid_: Mapping, shortcut

**Gesture file**:
The user's definitions of gestures, their bindings and the assist tuning. A gesture file is only used once it passes its checks.
_Avoid_: Config, profile, keymap

**Target**:
A thing on screen that can be selected, such as a button, a text field or a window's title bar.
_Avoid_: Widget, element, hotspot

**Assist**:
Help in landing on targets: friction slows the pointer over a target while the hand is aiming, and a tap near a target snaps to it.
_Avoid_: Aim assist, magnetism, snapping

### Cube world

**Arena**:
The box the cubes live in. Walls and stretch limits follow it when it changes.
_Avoid_: Box, room, bounds

**Shape**:
A solid in the Arena that hands can grab: a Primitive with its parameters. The scene starts with a row of five cubes.
_Avoid_: Cube, block, object

**Primitive**:
The kind of solid a Shape is, given by its parameters: per-axis size, roundness and taper. A Shape is never a mesh you edit (ADR 0004). Two hands stretching a Shape set one side's size.
_Avoid_: Mesh, model

**Material**:
What a Shape is made of: a preset (glass, wood, rubber, plastic, metal) with a colour, density, static and dynamic friction and restitution. Editing a preset changes every shape made of it.
_Avoid_: Substance, physics material

**Notch**:
The pill at the top centre of the cube world that opens into four big buttons: gravity, calibrate, reset and preview. Each does what its key (G, C, R, V) does, and a hand can tap them through the Overlay pointer. `O` pins it open.
_Avoid_: HUD, settings window, overlay panel

**Hot edge**:
The middle of the screen's top edge, and the closed Notch. A hand cursor or the mouse resting there about 300 ms opens the Notch; it closes once nothing has been over it for about a second.
_Avoid_: Hot corner, drawer

**Overlay pointer**:
A hand cursor over the Notch working it like a mouse: a pinch clicks, a pinch-drag moves at half the hand's speed once the hand has moved past a small dead zone (so a tap's drift doesn't turn the click into a drag). A pinch that starts over the Notch never grabs a Shape. The first hand in owns it until it leaves.
_Avoid_: Virtual mouse
