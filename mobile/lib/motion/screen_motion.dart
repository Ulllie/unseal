// The spring and the keyframes of the main screen, compared with SwiftUI in test/motion_test.dart.
import 'keyframes.dart';
import 'spring.dart';

/// The spring of every change of the main screen.
const screenSpring = SpringSpec(0.7, 0.12);

/// Shake after a failure.
final shakeFrames = Keyframes(0, const [
  Keyframe.cubic(-9, 0.08),
  Keyframe.cubic(8, 0.08),
  Keyframe.cubic(-6, 0.08),
  Keyframe.cubic(4, 0.08),
  Keyframe.cubic(-2, 0.08),
  Keyframe.cubic(0, 0.08),
]);

/// The lock breathes in as it opens.
final breathFrames = Keyframes(1, const [
  Keyframe.spring(1.07, 0.25, SpringSpec(0.5, 0.15)),
  Keyframe.spring(1, 0.45, SpringSpec(0.5, 0.3)),
]);

/// The shackle knocks when a request comes.
final knockFrames = Keyframes(0, const [Keyframe.linear(0, 0.5), Keyframe.cubic(-3.5, 0.17), Keyframe.cubic(0, 0.25)]);

/// A segment runs round the ring while iOS shows Face ID.
final orbitFrames = Keyframes(0, const [Keyframe.cubic(360, 1.1)]);

final rippleScale = Keyframes(1, const [Keyframe.linear(1, 0.35), Keyframe.cubic(1.2, 2.2), Keyframe.linear(1.2, 0.5)]);
final rippleOpacity =
    Keyframes(0, const [Keyframe.linear(0, 0.35), Keyframe.linear(0.55, 0.01), Keyframe.cubic(0, 2.19), Keyframe.linear(0, 0.5)]);
final badgeScale = Keyframes(1, const [Keyframe.linear(1, 0.9), Keyframe.cubic(1.55, 1.6), Keyframe.linear(1.55, 1.2)]);
final badgeOpacity =
    Keyframes(0, const [Keyframe.linear(0, 0.9), Keyframe.linear(0.6, 0.01), Keyframe.cubic(0, 1.59), Keyframe.linear(0, 1.2)]);
