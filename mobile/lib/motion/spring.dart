import 'dart:math';

import 'package:flutter/physics.dart';

/// The spring of SwiftUI: `.spring(duration:bounce:)`.
class SpringSpec {
  const SpringSpec(this.duration, this.bounce);

  final double duration;

  /// 0 (no overshoot) to 1.
  final double bounce;

  /// Distance to the target and speed after [t] seconds, starting [x0] away from it with speed [v0].
  (double, double) at(double t, double x0, double v0) {
    final omega = 2 * pi / duration;
    final zeta = 1 - bounce;
    final decay = exp(-zeta * omega * t);
    if (zeta >= 1) {
      final b = v0 + omega * x0;
      return ((x0 + b * t) * decay, (b - omega * (x0 + b * t)) * decay);
    }
    final wd = omega * sqrt(1 - zeta * zeta);
    final b = (v0 + zeta * omega * x0) / wd;
    final c = cos(wd * t), s = sin(wd * t);
    final x = (x0 * c + b * s) * decay;
    return (x, (b * c - x0 * s) * wd * decay - zeta * omega * x);
  }
}

/// Moves a value to [to] on a spring, keeping the speed it already has.
class SpringMove extends Simulation {
  SpringMove(this.spring, this.from, this.to, this.speed, {this.delay = 0});

  final SpringSpec spring;
  final double from, to, speed, delay;

  (double, double) _at(double time) {
    final t = time - delay;
    if (t <= 0) return (from, 0);
    final (x, v) = spring.at(t, from - to, speed);
    return (to + x, v);
  }

  @override
  double x(double time) => isDone(time) ? to : _at(time).$1;

  @override
  double dx(double time) => isDone(time) ? 0 : _at(time).$2;

  @override
  bool isDone(double time) {
    if (time <= delay) return false;
    final range = max((from - to).abs(), speed.abs() * spring.duration);
    if (range == 0) return true;
    // The envelope, not the value itself: the value also crosses the target half way.
    final t = time - delay;
    return exp(-(1 - spring.bounce) * 2 * pi / spring.duration * t) * (1 + t) < 0.0005;
  }
}
