# Hand sensing: a live virtual hand that grabs, and room for more sensors

Question: how should terrain upgrade its hand sensing so a virtual pair of hands copies the real ones live and grabs a cube as if it were real, and how should the app be shaped now so more sensors can be added later?

Read 2026-10-20 for terrain, on `research-hand-sensing` (main f8db781). Builds on `hand-depth.md` and `hogs-hand-object-gaussians.md`, which it doesn't repeat. **Verdict: no new model is needed. The full articulated 3D hand is already in every `HandFrame`, unused.** Our ONNX landmark model already outputs MediaPipe's metric world landmarks, and `Hand::world` carries all 21. A posed virtual hand is that skeleton, placed at the palm position `CameraModel` already solves, and driven onto an MIT-licensed rigged glTF hand by closed-form bone rotations. Grabbing "as if real" should follow the shipped VR systems: per-bone colliders that follow the tracked hand by velocity, plus a contact-gated grasp assist. Pure physical friction grasp is not on the table: our depth bias (3–5 cm in a fist, `hand-depth.md`) is larger than a fingertip. For more sensors, the smallest seam is a shared host clock and a per-stream recording. Fusion waits until a second sensor exists.

## Recommendation: slices to ticket, in order

Each slice is testable through seams that exist today: seam A (a replay `HandSource` driving headless Bevy, `crates/terrain-app/tests/it/support`) and seam B (image → `HandFrame` parity goldens, `crates/terrain-hands/tests/fixtures/hands`).

0. **Prerequisite: land `hand-depth.md` items 1–2** (palm-only depth fit, log-z Kalman). Every contact test below depends on z, and z is the weakest axis.
1. **Hand skeleton in camera space (terrain-hands, no Bevy).** One pure function: `Hand` plus the solved origin gives 21 joint positions in metres, in the same level camera space as `HandState::position`. It reuses `CameraModel::locate`'s origin, which is already computed. Test: seam B. On `tracked.json` the skeleton's palm centre equals `HandState::position`, and bone lengths stay within a tolerance across frames.
2. **Show it in the scene: joints and bones as spheres and capsules (terrain-app).** This needs an *absolute* hand-to-scene mapping, alongside the relative clutch. Test: seam A. A `Pose` replay puts the index-tip entity where the mapping says.
3. **Rigged mesh.** Load the WebXR `generic-hand` glb (MIT, 25 joints), and set each joint's rotation by swing-only shortest-arc fitting, with bone lengths fixed from calibration. Test: seam A. The skinned joints' world positions are within a few mm of slice 1's skeleton on fixture frames.
4. **Collider hand.** Each bone gets a capsule on a kinematic body, driven by `LinearVelocity` and `AngularVelocity` toward its target, the way `steer` already drives held shapes. Collision layers keep hands off the walls and off each other. Test: seam A. An open hand swept through a resting cube pushes it, and gravity on vs off behaves as today.
5. **Contact-gated grasp.** When the thumb (or palm) and at least one opposing finger touch the same Shape, it attaches to the existing `Held` and `steer` path. It releases when the thumb–finger gap opens past its value at grasp plus a margin. Pinch-clutch stays for the Overlay and as a fallback. Test: seam A. A replayed hand closing on a cube from two sides lifts it, and opening drops it under gravity.
6. **Sensor-time seam.** Add one app-wide monotonic epoch shared by every source, and a recording directory with one file per stream (today's `frames.json` becomes the `hands` stream). Test: two recorded streams replay interleaved in timestamp order, and the existing desktop goldens still pass.
7. **Deferred until hardware exists:** per-sensor extrinsics, late fusion of per-sensor hand estimates, IMU prediction (section 4).

## 1. Articulated 3D hand from one RGB webcam

### What the model outputs, and what terrain already has
- The landmark model's tensors are presence, handedness, 21 "screen" landmarks (1×63, normalised by image size) and 21 "metric scale world landmarks" (1×63, "based on the GHUM hand model") [MP-card p.2]. Metric values come from "synthetic data, obtained via the GHUM model … fitted to 2D point projections" [MP-card p.1–2]. Only 2D accuracy is evaluated, as `hand-depth.md` noted.
- MediaPipe's graph: "World landmarks are real-world 3D coordinates in meters with the origin in the center of the given ROI". A `WorldLandmarkProjectionCalculator` then rotates them from the upright crop back to the image [MP-graph].
- **terrain already exposes and uses this.** `LANDMARK_MODEL`'s fourth output `Identity_3` is read as world landmarks and rotated back by the region rotation, as MediaPipe does (`crates/terrain-hands/src/landmarks.rs`, f8db781). `Hand::world` is mirrored with the frame (`frame.rs`), and `pinch_gap`, `finger_reaches` and `palm_rotation` already read it. Nothing in the app draws it in 3D: the preview draws a 2D skeleton on the camera image (`crates/terrain-app/src/preview.rs`, `BONES`).
- World landmarks have no camera-space translation. terrain's `CameraModel::locate` supplies it (`hand-depth.md`). So **posed 3D hand = solved origin + `world_in_camera(i)`**, which is slice 1. The hand's size is the model's GHUM prior, and the FOV calibration already absorbs it (`hand-depth.md`).
- Joint names: the 21 are WRIST, THUMB_CMC/MCP/IP/TIP, then MCP/PIP/DIP/TIP for each finger [MP-enum].

### From 21 points to a posed mesh
| Option | How | Licence | CPU | Rust feasibility |
|---|---|---|---|---|
| **Skeleton only** (spheres plus capsules) | Draw the 21 points and 20 bones | none | negligible | Trivial: Bevy primitives, the same capsules double as colliders (slice 4) |
| **Rigged glTF + closed-form rotations** | For each bone, the shortest-arc rotation from its rest direction (in its parent's frame) to the observed direction: the "swing" part of HybrIK's swing–twist split, which HybrIK computes analytically from 3D joints [HybrIK]. Twist (finger roll) isn't observable from 21 points; take it from the palm frame. Hold bone lengths at per-user values from calibration so the mesh doesn't stretch | WebXR `generic-hand` assets: **MIT** [WebXR-assets] | microseconds (about 20 quaternion ops per hand, unmeasured) | Good. The glb has one skin with **25 joints named after WebXR hand joints** and a 1,360-vertex mesh, checked by parsing `left.glb` at f4992299. Bevy loads glTF skins. |
| Learned IK (Minimal-Hand IKNet) | Network maps 3D joints → MANO rotations "in a single feed-forward pass", 100 fps [MinimalHand] | **MANO** (non-commercial [MANO]) | small, but a second model | Possible via `ort`, licence blocks it |
| MANO / GHUM fit | Optimise a parametric hand to the points | MANO non-commercial [MANO]. GHUM: code repo Apache-2.0, but the **model is behind a request form** with terms not shown in the repo [GHUM] (**unverified** licence) | iterative solve per frame | Heavy, and the licence is unclear |
| Generic IK solver (`k` crate) | Jacobian IK per finger chain | Apache-2.0 [k] | small | Works, but closed-form swing is simpler, since every joint position is already known |

Mapping MediaPipe's 21 onto the OpenXR / WebXR joint set (needed by the glb and by any future runtime):
- OpenXR `XR_EXT_hand_tracking` defines 26 joints: palm, wrist, 4 thumb (metacarpal, proximal, distal, tip) and 5 per finger (metacarpal, proximal, intermediate, distal, tip) [XR-hand]. WebXR Hand Input has the same set minus palm (25) [WebXR-hand].
- OpenXR finger joints "are named after the corresponding bone at the further end of the bone from the finger tips" [XR-hand]. So `INDEX_PROXIMAL` = MediaPipe INDEX_FINGER_MCP (5), `INTERMEDIATE` = PIP (6), `DISTAL` = DIP (7), `TIP` = 8. Thumb: `THUMB_METACARPAL` = THUMB_CMC (1), `PROXIMAL` = MCP (2), `DISTAL` = IP (3), `TIP` = 4.
- **MediaPipe has no landmark for the four finger metacarpal bases or the palm joint.** OpenXR's palm is "the center of the middle finger's metacarpal bone" [XR-hand], which can be approximated as wrist→MIDDLE_MCP midpoint. Metacarpal bases can be interpolated between the wrist and each MCP. Both are approximations (engineering, not sourced). The glb's metacarpal joints barely move in real hands anyway.
- Axes differ. OpenXR: +Z along the bone away from the tip, +Y out of the back of the hand [XR-hand]. WebXR: −Z along the bone away from the wrist, −Y out of the palm [WebXR-hand]. Slice 3 has to convert once.
- OpenXR gives each joint a radius, "the distance from the joint to the skin", meant for sphere collision [XR-hand]. terrain has none, so slice 4 needs per-bone radius constants (scaled by the calibrated hand size).

## 2. Better or alternative models

| Model | Output | Accuracy (source's own figures) | CPU latency (source's own figures) | Licence | For terrain |
|---|---|---|---|---|---|
| MediaPipe hand landmark **full** (current) | 2D + metric 3D world, handedness | MNAE 10.09% ±1.73 across regions (lite 12.02%) [MP-card p.5] | Whole pipeline 17.12 ms CPU on a Pixel 6 [MP-guide]. terrain: 8–13 ms for the landmark model (`hand-depth.md`) | Apache-2.0 [MP-card] | Keep |
| MediaPipe lite | same | MNAE 12.02% [MP-card p.5] | not separately published in the current guide | Apache-2.0 | Only if CPU gets tight; less accurate |
| MediaPipe Tasks `hand_landmarker.task` | Bundle of palm + landmark models; the guide still links the Oct 2021 card [MP-guide] | — | 17.12 ms CPU, Pixel 6 [MP-guide] | Apache-2.0 | Whether its weights differ from the `hand_landmark_full.tflite` we convert is **unverified**. Checking means diffing the tflite inside the `.task` zip against `models/SOURCES.json`'s sha256 |
| RTMPose-m hand (Hand5) | **2D only**, 21 COCO-WholeBody keypoints, 256×256 | PCK@0.2 96.4 / AUC 83.9 on Hand5 [RTMPose] | ORT CPU latency column is **blank** for the hand model, 2.581 GFLOPs [RTMPose] | Apache-2.0 [RTMPose] | Not an upgrade: losing world landmarks costs us 3D. ONNX is offered, so it's feasible via `ort` |
| RTMW3D-L/X | Whole-body 3D keypoints, 384×288, needs a person detector | COCO-WholeBody AP 0.678/0.680, H3WB MPJPE 0.056/0.057 [RTMPose3D] | none published | Apache-2.0 | No: whole-body, large, no hand-specific 3D figures |
| HaMeR, WiLoR, MobRecon, Fast-HaMeR | MANO mesh | see `hand-depth.md` | GPU, or (MobRecon) 83 FPS on an A14 | **MANO** non-commercial [MANO]; WiLoR CC-BY-NC-ND | No, as `hand-depth.md` found |

Conclusion: no published, CPU-real-time, permissively licensed model beats MediaPipe full for metric 3D hand joints. The gains are in what terrain does with its output (sections 1, 3) and in depth (`hand-depth.md`), not in swapping models.

## 3. Physical grasp in avian3d / Bevy

### What avian3d 0.7.0 (our Cargo.lock) offers
All from the crate source, `avian3d-0.7.0/src`:
- **Kinematic bodies** "are not affected by any external forces or collisions. They will realistically affect colliding dynamic bodies… Unlike static bodies, kinematic bodies can have velocity" (`dynamics/rigid_body/mod.rs`). They have "infinite mass and angular inertia" (same file). Moving a body by writing its position "is similar to teleporting the body… [it] can move inside walls". The advice is to set `LinearVelocity` / `AngularVelocity` instead (same file). terrain's `steer` already does this for held shapes (`crates/terrain-app/src/lib.rs`).
- **Joints:** `FixedJoint`, `DistanceJoint`, `PrismaticJoint`, `RevoluteJoint`, `SphericalJoint`, with `JointFrame` anchors, `JointDamping`, `JointForces` (readable, e.g. to break a joint) and `JointDisabled` (`dynamics/joints/mod.rs`). **Motors exist only on revolute and prismatic joints** (`AngularMotor`/`LinearMotor` in `revolute.rs`, `prismatic.rs`; no motor in `spherical.rs`). The default `MotorModel::SpringDamper` (frequency Hz, damping ratio) "is unconditionally stable" (`motor.rs`).
- **Contacts:** `CollisionStart` / `CollisionEnd` for entities with `CollisionEventsEnabled`, readable as messages or observers (`collision/collision_events.rs`). `CollidingEntities`, a `Collisions` system param, and `ContactPair::total_normal_impulse` (`collision/contact_types`). `Sensor` colliders report without responding (`collision/collider/mod.rs`). `CollisionLayers { memberships, filters }` (`collision/collider/layers.rs`). `CollisionHooks` for custom filtering (`collision/hooks.rs`).
- **Timing:** physics runs in `FixedPostUpdate` (`lib.rs`) at Bevy's default 64 Hz (`bevy_time-0.19.1/src/fixed.rs`, 15,625 µs), with `SubstepCount` defaulting to 6 (`dynamics/solver/schedule.rs`). `SweptCcd` and `SpeculativeMargin` exist for fast bodies (`dynamics/ccd/mod.rs`). terrain uses `PhysicsPlugins::default()`.

### Three ways to put a hand in the physics world
1. **Kinematic bones driven by velocity.** One body per bone (capsule), velocity = (target − current)/dt each step. This is Ultraleap's Physical Hands "Soft Contact": it sets each bone's rigidbody velocity from `delta / Time.fixedDeltaTime` with a dead zone (`SoftContactBone.cs`) [UL-hands]. In avian it's cheap and needs no joints. **Risk:** kinematic means infinite mass, so a webcam glitch that drives a finger 3 cm into a cube against a wall will shove it hard. Clamp bone speed (as `STEER_MAX_SPEED` does) and drop bones on low-confidence frames.
2. **Dynamic bones following targets through joints and motors** ("physics hand"). Ultraleap's "Hard Contact" builds the hand from Unity `ArticulationBody` joints with drives and limits, e.g. knuckle x-drive limits ±45° (`HardContactBone.cs`) [UL-hands]. In avian 0.7 this means a revolute joint per finger hinge, with motors toward the target angle. The MCP's two degrees of freedom need two stacked revolutes (spherical joints have no motor). The upside is bounded force: fingers stop at the cube instead of passing through. The cost is about 16 joints per hand and tuning. **Defer**, unless option 1 plus the grasp assist feels wrong.
3. **Analytic contact forces** (Höll et al., IEEE VR 2018). The tracked phalanx may penetrate. Each contact applies a spring force γ(Cᵢ − pⱼ) toward the surface point (γ = 100 in their experiments), with Coulomb friction cones deciding stick vs slide. The hand is drawn frozen at first contact to hide penetration [Hoell]. It ran at over 60 fps with Leap Motion input [Hoell]. It's the most "real" (sliding, spinning), but it relies on Leap-grade 3D phalanx tracking.

### Grasp assist: what shipped systems actually do
- **Meta Interaction SDK, `TouchHandGrabInteractor`:** a "collisions-based, grab interaction model". "Selection begins when finger tips overlap with an associated interactable". "Upon selection, the distance between the fingers and thumb is cached and is used for determining the point of release" [Meta-touch].
- **Meta `HandGrabInteractable`:** pinch and palm grab rules, with each finger set to Required, Optional or Ignored, and release on "All Released" or "Any Released". The default transformer moves the object directly and it "clips through colliders". `GrabFreePhysicsTransformer` instead sets rigidbody velocities in FixedUpdate. A `SyntheticHand` plus `HandGrabStateVisual` constrain the drawn fingers to wrap the object [Meta-grab].
- **Ultraleap Physical Hands, `GrabHelperObject.cs`:** a hand can grab only with "thumb or palm contacting, and at least one (non-thumb) finger", counting only a finger's outer bones (not the proximal, and only the distal for the pinky). The contacting bones must face each other, with a dot-product threshold of −0.2 (where −1 means directly facing). Minimum curl strength is 0.1 and the pinch distance 1 cm. A held object moves by velocity, or by `MovePosition` if kinematic. On release it's thrown with averaged recent velocity, then grabbing is ignored for 0.5 s [UL-hands].
- **OpenXR `XR_EXT_hand_interaction`:** pinch, grasp ("making a fist") and aim values "may not be mutually exclusive when the input is provided by a hand tracking device" [XR-hand]. This matches terrain's note that a fist often also reads as a pinch (`HandState::fist`).

**For terrain:** option 1 colliders, with Ultraleap's rule as the attach test: thumb or palm in contact, plus one opposing finger bone, facing. Once attached, hand the Shape to the existing `Held` / `steer` path, which already moves it by velocity, so it shoves and is stopped by walls. Release on Meta's rule: the gap grows past its value at grasp. Add a throw from averaged velocity (Ultraleap) if the user wants throwing. The bone colliders should be `Sensor`s while a grasp is held, or else filtered from the held Shape by `CollisionLayers` / hooks, so the fingers don't fight the carried body (engineering, not sourced). Draw the fingers clamped to the surface, as Meta's `HandGrabStateVisual` and Höll's frozen hand do.

### Jitter and latency with our webcam
- Lag: at the measured 75–100 ms capture-to-display (preview `Latency`, per the brief; not re-measured here), a hand moving 0.5 m/s is drawn 4–5 cm behind the real one (arithmetic). The user sees only the virtual hand touching the virtual cube, so lag hurts feel, not grasp correctness.
- Rate mismatch: the camera gives 30 Hz (`capture.rs` `FPS`), physics steps at 64 Hz. Bone targets must be interpolated or held between frames. Driving by velocity toward a held target over `STEER_SECONDS` (30 ms) already smooths this.
- Noise vs contact size: monocular depth noise is about 6 mm per pixel of span at 0.5 m, and the fist bias 3–5 cm (`hand-depth.md`). Both are bigger than a fingertip radius. Physically squeezing a 15 cm cube between thumb and finger will flicker in and out of contact along z. That's why the attach test should be contact-*gated*, then held by the gap rule rather than by continued contact, and why slice 0 comes first.
- Prediction: OpenXR runtimes locate joints at a requested `XrTime` [XR-hand], i.e. they extrapolate to display time. terrain could extrapolate bone targets by the known latency using the Kalman velocity. Whether this beats the overshoot it adds at 30 Hz is **unverified**. Try it behind a setting.

## 4. Multi-sensor data flow

### Where terrain is today
- **Clock:** `CameraFrame::captured` is the driver's buffer timestamp on `CLOCK_MONOTONIC`, falling back to dequeue time (`capture.rs`, `driver_instant`). `HandFrame::t_ms` counts from **the tracker thread's own start** (`live.rs`), and `ReplaySource` re-stamps from its own zero (`source.rs`). So two sources' `t_ms` are not on one clock. That's harmless with one sensor, wrong with two.
- **Threads:** one capture-and-decode thread, plus one tracker thread that writes into a newest-only slot (`live.rs`, `Shared`). Newest-only is right for 30 Hz poses and wrong for an IMU, whose every sample matters to integration.
- **Recording:** `replay_clip --save-frames` writes mirrored `HandFrame` JSON. Desktop clips pair `frames.json` with a user-confirmed `golden.log` (`crates/terrain-desktop/tests/it/goldens.rs`).

### Prior art
- **ROS:** every stamped message carries `std_msgs/Header { stamp, frame_id }`, the "timestamp" plus the "transform frame with which this data is associated" [ROS-header]. `sensor_msgs/Imu` adds covariances, with a −1 convention for "no estimate" [ROS-imu]. `message_filters` synchronises channels by header timestamp with ExactTime, ApproximateEpsilonTime or an adaptive ApproximateTime policy [ROS-mf-doc]. Its queue "will tend to drop many messages with a queue size of 1. At least 2 is recommended" (`approximate_time.hpp`) [ROS-mf].
- **Rerun:** each logged datum is on "one or more timelines". `log_time` is automatic, and custom timelines (frame number, sensor time) can be sequences, Unix-ns timestamps or durations [Rerun-time]. Data is entity path + components [Rerun-ec]. The `rerun` crate is 0.38.1 [Rerun-crate].
- **OpenXR:** hand joints are located "at" a requested `time` in a chosen `baseSpace` [XR-hand]. In other words: one host clock, explicit frames.
- **Rust crates (versions from crates.io, licences from GitHub's detection):** `mcap` 0.26.0, MIT, multi-stream log files [MCAP]. `adskalman` 0.18.0, Apache-2.0, Kalman and RTS smoothing on nalgebra [adskalman]. `crossbeam-channel` 0.5.17. Plain `std::sync::mpsc` is enough for one consumer.
- **Fusion:** the Kalman filter as in Welch & Bishop [Kalman]. For orientation from an IMU, complementary filters on SO(3) [Mahony].

### The smallest seam to add now (slice 6)
1. **One host epoch.** Create a single `Instant` at app start and pass it to every source, so all `t_ms` share it. `LiveTracker::spawn` takes it instead of making its own `started`. `HandFrame` keeps `t_ms` as host time. Sensor-native time, when a device has one, goes in the recording only. This is the ROS `stamp` idea without `frame_id` yet.
2. **Keep `HandSource` as is.** A second camera is just another `HandSource`, and a future Leap or phone source too: anything that yields hands. Don't generalise it to `Source<T>` yet.
3. **Recording as a directory of streams**, one file per stream with `t_ms` on the shared epoch. Today's `frames.json` is the first stream (`hands`). Replay merges by `t_ms`. Keep JSON while there's one stream. MCAP is the upgrade once binary streams (IMU, depth) arrive [MCAP].

### Deferred, and how it should look when it comes
- **Per-sensor thread → bounded queue into Bevy.** Newest-only slot for pose estimators (as now), a FIFO for IMU or glove samples. Drained in `PreUpdate` into a sorted buffer.
- **Extrinsics:** add a `rig_from_sensor` transform per sensor to `calibration.json`. Today's `CameraModel.tilt` is the one-sensor special case. A second camera's extrinsics come from both cameras seeing the same palm at once during calibration (engineering suggestion).
- **Late fusion first:** each camera gives a `HandState` in its own frame → transform into the rig → a per-hand Kalman on palm position, with measurement variance from each sensor's `locate` residual. Early fusion (triangulating landmarks across two synced cameras) removes the depth bias (`hand-depth.md`). It needs synced capture and is a bigger slice.
- **IMU or glove:** a complementary filter for orientation [Mahony], or a Kalman prediction at IMU rate corrected by camera poses at 30 Hz. This is also the principled answer to the 75–100 ms lag.
- **Rerun as a debug sink** behind a dev feature: log `HandState`, bones and contacts on a sensor-time timeline. Not a dependency of the app proper.

## Answers (user, 2026-10-21)
1. **Sensors:** Raspberry Pis, each carrying several sensors. So the seam is a network one, not just a shared in-process clock: Pi samples arrive over the LAN, and Pi and host clocks must be synced (e.g. chrony/PTP) or offset-estimated. **Not yet researched**: transport, clock sync, Pi-side software.
2. **MANO:** not raised; WebXR MIT hand stays the path.
3. **Mapping:** 1:1 in metres.
4. **Contact grasp sits beside** the pinch clutch.
5. **Throwing:** a released shape keeps the hand's momentum.
6. **Look:** full skinned hand model straight away (skip the capsule-only view).

## Open questions for the user
1. **Which future sensors?** A second webcam, a depth camera (RealSense/Orbbec), an IMU or glove, Ultraleap, a phone? The answer decides whether slice 6 needs only a shared clock (cameras) or also FIFO queues and MCAP (IMU).
2. **MANO tolerance.** Is a research-only dependency ever acceptable (as an opt-in user download)? If not, the WebXR MIT hand plus closed-form rotations is the path, and HaMeR-family models stay out.
3. **Absolute vs clutch.** A copying hand needs an absolute hand→scene mapping. Should the virtual hand sit 1:1 in metres (so the cube's 15 cm reads as real), or scaled to the Arena as `GRAB_GAIN` 1.5 does today?
4. **Does contact grasp replace the pinch clutch** in the cube world, or sit beside it (e.g. contact grasp in "physics" mode, clutch for building and the Overlay)?
5. **Throwing:** should releasing a moving hand throw the shape (Ultraleap-style averaged velocity), or drop it dead?
6. **Look:** capsules (no asset, matches colliders) or the skinned WebXR mesh first?

## Unverified
- Whether `hand_landmarker.task`'s landmark weights differ from our `hand_landmark_full.tflite`.
- GHUM model licence terms (behind a request form).
- RTMPose hand CPU latency (blank in the source table).
- Benefit of latency prediction at 30 Hz.
- The metacarpal-base and palm-joint approximations, and the claim that fingers should be sensors while grasping: engineering judgement, not sourced.
- The 75–100 ms and 53 ms latency figures come from the brief, not re-measured here.

## Sources
- [MP-card] Model Card, MediaPipe Hands (Lite/Full), Oct 2021: https://storage.googleapis.com/mediapipe-assets/Model%20Card%20Hand%20Tracking%20(Lite_Full)%20with%20Fairness%20Oct%202021.pdf
- [MP-guide] MediaPipe Hand Landmarker guide: https://developers.google.com/edge/mediapipe/solutions/vision/hand_landmarker
- [MP-graph] `mediapipe/modules/hand_landmark/hand_landmark_cpu.pbtxt` @ e945020f59c3a287e0130d3b6b350b665455c9f0: https://github.com/google-ai-edge/mediapipe/blob/e945020f59c3a287e0130d3b6b350b665455c9f0/mediapipe/modules/hand_landmark/hand_landmark_cpu.pbtxt
- [MP-enum] `HandLandmark` in `mediapipe/tasks/python/vision/hand_landmarker.py` @ e945020: https://github.com/google-ai-edge/mediapipe/blob/e945020f59c3a287e0130d3b6b350b665455c9f0/mediapipe/tasks/python/vision/hand_landmarker.py
- [XR-hand] OpenXR 1.1 specification, `XR_EXT_hand_tracking` (rev 4) and `XR_EXT_hand_interaction`: https://registry.khronos.org/OpenXR/specs/1.1/html/xrspec.html#XR_EXT_hand_tracking
- [WebXR-hand] WebXR Hand Input Module Level 1: https://www.w3.org/TR/webxr-hand-input-1/
- [WebXR-assets] immersive-web/webxr-input-profiles, `packages/assets` (assets MIT) @ f4992299601614adbfefd398dc8e281556bb7444: https://github.com/immersive-web/webxr-input-profiles/tree/f4992299601614adbfefd398dc8e281556bb7444/packages/assets/profiles/generic-hand
- [HybrIK] Li et al., HybrIK, CVPR 2021: https://arxiv.org/abs/2011.14672
- [MinimalHand] Zhou et al., Monocular Real-time Hand Shape and Motion Capture using Multi-modal Data, CVPR 2020: https://arxiv.org/abs/2003.09572
- [MANO] MANO licence: https://mano.is.tue.mpg.de/license.html
- [GHUM] google-research/ghum README @ 3ef52111c1fabc301880818f5a547570e926a76b: https://github.com/google-research/google-research/tree/3ef52111c1fabc301880818f5a547570e926a76b/ghum
- [k] openrr/k: https://github.com/openrr/k
- [RTMPose] mmpose `projects/rtmpose/README.md` @ 759b39c13fea6ba094afc1fa932f51dc1b11cbf9 (Hand 2d table): https://github.com/open-mmlab/mmpose/blob/759b39c13fea6ba094afc1fa932f51dc1b11cbf9/projects/rtmpose/README.md
- [RTMPose3D] mmpose `projects/rtmpose3d/README.md` @ 759b39c; RTMW report https://arxiv.org/abs/2407.08634
- [UL-hands] ultraleap/UnityPlugin (Apache-2.0) @ 08ea531c78d70364ae13d3a02467bbcb6404d582, `Packages/Tracking/Physical Hands/Runtime/Scripts/` (`Helpers/GrabHelperObject.cs`, `Soft Contact/SoftContactBone.cs`, `Hard Contact/HardContactBone.cs`): https://github.com/ultraleap/UnityPlugin/tree/08ea531c78d70364ae13d3a02467bbcb6404d582/Packages/Tracking/Physical%20Hands/Runtime/Scripts
- [Hoell] Höll, Oberweger, Arth, Lepetit, Efficient Physics-Based Implementation for Realistic Hand-Object Interaction in Virtual Reality, IEEE VR 2018: https://www.tugraz.at/fileadmin/user_upload/Institute/ICG/Images/team_lepetit/publications/hoell_vr18.pdf
- [Meta-grab] Meta Interaction SDK, Hand Grab Interaction: https://developers.meta.com/horizon/documentation/unity/unity-isdk-hand-grab-interaction/
- [Meta-touch] Meta Interaction SDK API, `TouchHandGrabInteractor` (v77): https://developers.meta.com/horizon/reference/interaction/v77/class_oculus_interaction_touch_hand_grab_interactor
- avian3d 0.7.0 source (crates.io, checksum in Cargo.lock): https://docs.rs/avian3d/0.7.0 ; Bevy `bevy_time` 0.19.1 `fixed.rs`: https://docs.rs/bevy_time/0.19.1
- [ROS-header] ros2/common_interfaces `std_msgs/msg/Header.msg` @ 56be9f336d3ed54d18b3821d3b2b183123ec17d8: https://github.com/ros2/common_interfaces/blob/56be9f336d3ed54d18b3821d3b2b183123ec17d8/std_msgs/msg/Header.msg ; [ROS-imu] same commit, `sensor_msgs/msg/Imu.msg`
- [ROS-mf] ros2/message_filters `include/message_filters/sync_policies/approximate_time.hpp` @ 945d6ebe9c84eebb25cc7b021e080fde9a9e02d2: https://github.com/ros2/message_filters/blob/945d6ebe9c84eebb25cc7b021e080fde9a9e02d2/include/message_filters/sync_policies/approximate_time.hpp ; [ROS-mf-doc] `doc/index.rst`, same commit
- [Rerun-time] Rerun, Timelines: https://rerun.io/docs/concepts/timelines ; [Rerun-ec] Entity-component: https://rerun.io/docs/concepts/entity-component ; [Rerun-crate] https://crates.io/crates/rerun
- [MCAP] foxglove/mcap, Rust crate `mcap`: https://github.com/foxglove/mcap ; [adskalman] https://github.com/strawlab/adskalman-rs
- [Kalman] Welch & Bishop, An Introduction to the Kalman Filter, UNC TR 95-041: https://www.cs.unc.edu/techreports/95-041.pdf
- [Mahony] Mahony, Hamel, Pflimlin, Nonlinear Complementary Filters on the Special Orthogonal Group, IEEE TAC 2008, doi 10.1109/TAC.2008.923738: https://ieeexplore.ieee.org/document/4608934/
