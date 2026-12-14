import 'dart:convert';
import 'dart:io';

import 'package:flutter_test/flutter_test.dart';
import 'package:unseal/motion/screen_motion.dart';
import 'package:unseal/motion/spring.dart';

/// Compares the animations with numbers taken from SwiftUI itself (scripts/swiftui-curves.swift).
void main() {
  final file = jsonDecode(File('test/fixtures/swiftui_curves.json').readAsStringSync()) as Map<String, dynamic>;
  final step = (file['step'] as num).toDouble();
  final curves = (file['curves'] as Map<String, dynamic>).map((k, v) => MapEntry(k, (v as List).cast<num>()));

  void compare(String name, double Function(double t) dart, double tolerance) => test(name, () {
        final expected = curves[name]!;
        // The last sample may lie on the very edge of the last frame.
        for (var i = 0; i < expected.length - 1; i++) {
          expect(dart(i * step), closeTo(expected[i], tolerance), reason: '$name at ${(i * step).toStringAsFixed(2)} s');
        }
      });

  for (final name in curves.keys.where((k) => k.startsWith('spring '))) {
    final p = name.split(' ');
    final spring = SpringSpec(double.parse(p[1]), double.parse(p[2]));
    compare(name, (t) => 1 + spring.at(t, -1, 0).$1, 0.0005);
  }
  compare('shake', shakeFrames.at, 0.01);
  compare('breath', breathFrames.at, 0.0005);
  compare('knock', knockFrames.at, 0.005);
  compare('orbit', orbitFrames.at, 0.1);
  compare('ripple scale', rippleScale.at, 0.0005);
  compare('ripple opacity', rippleOpacity.at, 0.002);
  compare('badge scale', badgeScale.at, 0.0005);
  compare('badge opacity', badgeOpacity.at, 0.002);

  test('a spring that is turned round keeps its speed', () {
    const spring = SpringSpec(0.5, 0.2);
    final there = SpringMove(spring, 0, 1, 0);
    final back = SpringMove(spring, there.x(0.1), 0, there.dx(0.1));
    expect(back.x(0), closeTo(there.x(0.1), 1e-9));
    expect(back.x(0.01), greaterThan(back.x(0)));
    expect(back.x(3), 0);
  });
}
