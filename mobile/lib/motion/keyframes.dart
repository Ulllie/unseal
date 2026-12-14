import 'spring.dart';

enum _Kind { linear, cubic, spring }

class Keyframe {
  const Keyframe.linear(this.to, this.duration)
      : _kind = _Kind.linear,
        _spring = null;

  /// Meets the cubic keyframes next to it without a change of speed.
  const Keyframe.cubic(this.to, this.duration)
      : _kind = _Kind.cubic,
        _spring = null;
  const Keyframe.spring(this.to, this.duration, SpringSpec spring)
      : _kind = _Kind.spring,
        _spring = spring;

  final double to, duration;
  final _Kind _kind;
  final SpringSpec? _spring;
}

/// One `KeyframeTrack` of SwiftUI.
class Keyframes {
  Keyframes(this.initial, this.frames);

  final double initial;
  final List<Keyframe> frames;

  late final double duration = frames.fold(0, (sum, f) => sum + f.duration);

  /// Speed where frame [i] ends and the next one begins.
  double _speed(int i) {
    if (i < 0 || i + 1 >= frames.length) return 0;
    final a = frames[i], b = frames[i + 1];
    final before = i == 0 ? initial : frames[i - 1].to;
    // Next to a straight frame the curve takes over its speed.
    if (a._kind == _Kind.linear) return (a.to - before) / a.duration;
    if (b._kind == _Kind.linear) return (b.to - a.to) / b.duration;
    return (b.to - before) / (a.duration + b.duration);
  }

  double at(double time) {
    var from = initial, speed = 0.0, t = time < 0 ? 0.0 : time;
    for (var i = 0; i < frames.length; i++) {
      final f = frames[i];
      final inside = t < f.duration;
      switch (f._kind) {
        case _Kind.linear:
          if (inside) return from + (f.to - from) * t / f.duration;
          from = f.to;
          speed = 0;
        case _Kind.cubic:
          if (inside) {
            final u = t / f.duration, u2 = u * u, u3 = u2 * u;
            return from * (2 * u3 - 3 * u2 + 1) +
                f.to * (3 * u2 - 2 * u3) +
                f.duration * (_speed(i - 1) * (u3 - 2 * u2 + u) + _speed(i) * (u3 - u2));
          }
          from = f.to;
          speed = 0;
        case _Kind.spring:
          // A spring frame may end before the spring has settled; the next one goes on from there.
          final (x, v) = f._spring!.at(inside ? t : f.duration, from - f.to, speed);
          if (inside) return f.to + x;
          from = f.to + x;
          speed = v;
      }
      t -= f.duration;
    }
    return from;
  }

  double loop(double time) => at(time % duration);
}
