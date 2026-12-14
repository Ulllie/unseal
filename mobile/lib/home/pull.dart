/// How far the confirming swipe has gone, as the ring and the lock show it.
class Pull {
  const Pull(double progress)
      : lift = progress,
        glow = progress,
        glowOpacity = progress > 0 ? 1 : 0;
  const Pull.released({required this.lift, required this.glow, required this.glowOpacity});

  static const none = Pull(0);

  /// The shackle rises, 0…1.
  final double lift;

  /// The ring glows, 0…1. When the swipe is let go the glow fades as it is, without shrinking.
  final double glow;
  final double glowOpacity;

  /// The way back to nothing; [t] goes from 0 to 1 and may overshoot.
  Pull release(double t) => Pull.released(lift: lift * (1 - t), glow: glow, glowOpacity: (glowOpacity * (1 - t)).clamp(0, 1));
}
