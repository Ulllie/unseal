import 'package:cupertino_ui/cupertino_ui.dart';
import 'package:flutter/foundation.dart';

abstract final class Palette {
  static const screen = Color(0xFF050506);
  static const label2 = Color.fromRGBO(235, 235, 245, 0.6);
  static const label3 = Color.fromRGBO(235, 235, 245, 0.42);
  static const blue = Color(0xFF0A84FF);
  static const green = Color(0xFF30D158);
  static const red = Color(0xFFFF453A);
  static const orange = Color(0xFFFF9F0A);
  static const keyholeIdle = Color(0xFF1C1C1E);
  static const white = Color(0xFFFFFFFF);
}

/// Tracking that iOS applies to San Francisco by itself and Flutter does not. Measured against system text; for the
/// large sizes it also makes up for the fixed optical size (28) of the font that Flutter gets.
double _tracking(double size) => switch (size) {
      11 => 0.06,
      12 => 0,
      13 => -0.08,
      15 => -0.23,
      17 => -0.43,
      // The failure title fits its line with 0.1 pt to spare: a hair narrower than measured, never wider.
      26 => 0.28,
      34 => 0.38,
      _ => 0,
    };

bool get _android => defaultTargetPlatform == TargetPlatform.android;

/// San Francisco on iOS, Roboto on Android.
TextStyle systemFont(double size, {FontWeight weight = FontWeight.w400, Color color = Palette.white, double tracking = 0}) => TextStyle(
      inherit: false,
      fontFamily: _android ? 'Roboto' : (size < 20 ? 'CupertinoSystemText' : 'CupertinoSystemDisplay'),
      fontSize: size,
      fontWeight: weight,
      color: color,
      letterSpacing: (_android ? 0 : _tracking(size)) + tracking,
      textBaseline: TextBaseline.alphabetic,
    );

TextStyle codeFont(double size) => TextStyle(
      inherit: false,
      fontFamily: _android ? 'monospace' : '.AppleSystemUIFontMonospaced',
      fontFamilyFallback: const ['Menlo'],
      fontSize: size,
      fontWeight: FontWeight.w700,
      color: Palette.white,
    );

bool reduceMotion(BuildContext context) =>
    MediaQuery.disableAnimationsOf(context) || View.of(context).platformDispatcher.accessibilityFeatures.reduceMotion;
