import 'package:flutter/widgets.dart';
import 'package:unseal_native/unseal_native.dart';

import '../sheets/add_mac_sheet.dart';
import '../sheets/macs_sheet.dart';
import '../sheets/settings_sheet.dart';
import '../strings.dart';
import '../theme.dart';
import '../widgets/buttons.dart';
import 'hero_view.dart';
import 'pull.dart';
import 'swap.dart';
import 'swipe_to_unlock.dart';

/// Symbols of the main screen, to be loaded before it appears.
List<SymbolKey> homeSymbols(String biometry) => [
      ('gearshape', 17, SymbolWeight.medium),
      ('laptopcomputer', 17, SymbolWeight.medium),
      ('lock.fill', 11, SymbolWeight.regular),
      ('lock.slash', 34, SymbolWeight.regular),
      ('qrcode.viewfinder', 17, SymbolWeight.semibold),
      ('shield.lefthalf.filled', 17, SymbolWeight.semibold),
      ('chevron.right', 22, SymbolWeight.semibold),
      (biometry, 22, SymbolWeight.semibold),
      (biometry, 17, SymbolWeight.semibold),
    ];

/// One screen that changes its meaning: ready, a request, its result.
class HomeScreen extends StatefulWidget {
  const HomeScreen({super.key, required this.client});

  final UnsealClient client;

  @override
  State<HomeScreen> createState() => _HomeScreenState();
}

class _HomeScreenState extends State<HomeScreen> {
  final _pull = ValueNotifier(Pull.none);
  late final _feel = _NativeFeel(widget.client.ui);
  late Snapshot _seen = widget.client.snapshot;

  @override
  void initState() {
    super.initState();
    widget.client.addListener(_changed);
  }

  @override
  void dispose() {
    widget.client.removeListener(_changed);
    _pull.dispose();
    super.dispose();
  }

  void _changed() {
    final now = widget.client.snapshot, ui = widget.client.ui;
    if (now.successCount != _seen.successCount) ui.feedback(Haptic.success);
    if (now.failureCount != _seen.failureCount) ui.feedback(Haptic.error);
    if (now.requestCount != _seen.requestCount) ui.feedback(Haptic.light);
    setState(() => _seen = now);
  }

  @override
  Widget build(BuildContext context) {
    final client = widget.client, s = _seen;
    return MediaQuery.withNoTextScaling(
      child: ColoredBox(
        color: Palette.screen,
        child: SafeArea(
          child: Column(children: [
            _Header(client: client),
            const SizedBox(height: 12),
            Expanded(
              child: AnimatedAlign(
                // The panel that asks for a finger takes the lower part of the screen; Face ID shows itself at the top.
                alignment: s.byFinger && s.phase == Phase.authenticating ? Alignment.topCenter : Alignment.center,
                duration: reduceMotion(context) ? Duration.zero : const Duration(milliseconds: 450),
                curve: Curves.easeInOutCubic,
                child: Column(mainAxisSize: MainAxisSize.min, children: [
                  HeroView(
                    phase: s.phase,
                    countdown: client.countdown,
                    requestCount: s.requestCount,
                    failureCount: s.failureCount,
                    pull: _pull,
                    byFinger: s.byFinger,
                  ),
                  const SizedBox(height: 36),
                  _StatusText(snapshot: s),
                  const SizedBox(height: 12),
                ]),
              ),
            ),
            SizedBox(height: 140, child: _Footer(client: client, pull: _pull, feel: _feel)),
          ]),
        ),
      ),
    );
  }
}

class _NativeFeel implements SwipeFeel {
  _NativeFeel(this._api);

  final PlatformUiApi _api;

  @override
  void prepare() => _api.swipePrepare();
  @override
  void begin() => _api.swipeBegin();
  @override
  void update(double progress) => _api.swipeUpdate(progress);
  @override
  void cancel() => _api.swipeCancel();
  @override
  void finish() => _api.swipeFinish();
  @override
  void stop() => _api.swipeStop();
}

class _Header extends StatelessWidget {
  const _Header({required this.client});

  final UnsealClient client;

  @override
  Widget build(BuildContext context) => Padding(
        padding: const EdgeInsets.fromLTRB(12, 12, 12, 0),
        child: Stack(alignment: Alignment.center, children: [
          Column(mainAxisSize: MainAxisSize.min, children: [
            Text('Unseal', style: systemFont(17, weight: FontWeight.w600)),
            const SizedBox(height: 5),
            _ConnectionIndicator(snapshot: client.snapshot),
          ]),
          Row(mainAxisAlignment: MainAxisAlignment.spaceBetween, children: [
            _icon('gearshape', Strings.settings, () => showSettings(context, client)),
            _icon('laptopcomputer', Strings.myMacs, () => showMacs(context, client)),
          ]),
        ]),
      );

  Widget _icon(String symbol, String label, VoidCallback onPressed) => Pressable(
        onPressed: onPressed,
        label: label,
        animated: false,
        builder: (context, p) => Opacity(
          opacity: 1 - 0.25 * p,
          child: SizedBox.square(
              dimension: 44, child: Center(child: SystemSymbol(symbol, size: 17, weight: SymbolWeight.medium, color: Palette.label2))),
        ),
      );
}

/// The name of the paired Mac and a dot for the state of the session.
class _ConnectionIndicator extends StatelessWidget {
  const _ConnectionIndicator({required this.snapshot});

  final Snapshot snapshot;

  (String, bool) get _summary {
    final macs = snapshot.macs;
    if (macs.isEmpty) return (Strings.noMacs, false);
    for (final m in macs) {
      if (m.id == snapshot.request?.macId || macs.length == 1) return (m.name, m.online);
    }
    final online = macs.where((m) => m.online).length;
    return (Strings.onMacs(macs.length, online), online > 0);
  }

  @override
  Widget build(BuildContext context) {
    final (text, on) = _summary;
    return MergeSemantics(
      child: Row(mainAxisSize: MainAxisSize.min, children: [
        TweenAnimationBuilder(
          tween: Tween(end: on ? 1.0 : 0.0),
          duration: const Duration(milliseconds: 300),
          curve: Curves.easeInOut,
          builder: (context, t, _) => CustomPaint(size: const Size.square(6), painter: _DotPainter(t)),
        ),
        const SizedBox(width: 6),
        Text(text, style: systemFont(13, color: Palette.label2)),
      ]),
    );
  }
}

class _DotPainter extends CustomPainter {
  _DotPainter(this.on);

  final double on;

  @override
  void paint(Canvas canvas, Size size) {
    final c = size.center(Offset.zero);
    canvas.drawCircle(c, 6, Paint()..color = Palette.green.withValues(alpha: 0.14 * on));
    canvas.drawCircle(c, 3, Paint()..color = Color.lerp(Palette.label3, Palette.green, on)!);
  }

  @override
  bool shouldRepaint(_DotPainter old) => old.on != on;
}

class _StatusText extends StatelessWidget {
  const _StatusText({required this.snapshot});

  final Snapshot snapshot;

  (String, String) get _copy {
    final s = snapshot, r = s.request;
    return switch (s.phase) {
      Phase.requested when r != null => (Strings.unlockBitwarden, Strings.request(r.account, r.browser, r.desktop, s.pendingCount - 1)),
      Phase.authenticating when r != null => (s.biometryName, Strings.confirmOn(r.desktop)),
      Phase.sending when r != null => (Strings.unlocking, Strings.sendingTo(r.desktop)),
      Phase.success when r != null => (Strings.unlocked, Strings.unlockedIn(r.browser, r.desktop)),
      Phase.failure => (s.failure?.title ?? '', s.failure?.message ?? ''),
      _ when s.macs.isEmpty => (Strings.addMacTitle, Strings.addMacHint),
      _ => (Strings.ready, s.status.isEmpty ? Strings.waiting : s.status),
    };
  }

  @override
  Widget build(BuildContext context) {
    final (title, subtitle) = _copy;
    return SizedBox(
      height: 92,
      width: double.infinity,
      child: Swap(
        id: title,
        phase: snapshot.phase,
        enterFrom: 10,
        leaveTo: -8,
        alignment: Alignment.topCenter,
        child: MergeSemantics(
          child: Padding(
            padding: const EdgeInsets.symmetric(horizontal: 32),
            child: Column(mainAxisSize: MainAxisSize.min, children: [
              Text(title, textAlign: TextAlign.center, style: systemFont(26, weight: FontWeight.w600, tracking: -0.5)),
              const SizedBox(height: 4),
              Flexible(
                // Whole lines only: what does not fit under a two-line title ends with an ellipsis.
                child: LayoutBuilder(
                  builder: (context, box) => Text(subtitle,
                      textAlign: TextAlign.center,
                      maxLines: (box.maxHeight / MediaQuery.textScalerOf(context).scale(18)).floor().clamp(1, 3),
                      overflow: TextOverflow.ellipsis,
                      style: systemFont(15, color: Palette.label2)),
                ),
              ),
            ]),
          ),
        ),
      ),
    );
  }
}

enum _FooterMode { secure, addMac, request, busy, failure }

class _Footer extends StatelessWidget {
  const _Footer({required this.client, required this.pull, required this.feel});

  final UnsealClient client;
  final ValueNotifier<Pull> pull;
  final SwipeFeel feel;

  _FooterMode get _mode => switch (client.snapshot.phase) {
        Phase.idle => client.snapshot.macs.isEmpty ? _FooterMode.addMac : _FooterMode.secure,
        Phase.success => _FooterMode.secure,
        Phase.requested => _FooterMode.request,
        Phase.authenticating || Phase.sending => _FooterMode.busy,
        Phase.failure => _FooterMode.failure,
      };

  @override
  Widget build(BuildContext context) {
    final mode = _mode;
    return Padding(
      padding: const EdgeInsets.only(bottom: 18),
      child: SizedBox.expand(
        child: Swap(
          id: mode,
          phase: client.snapshot.phase,
          enterFrom: 8,
          leaveTo: 6,
          alignment: Alignment.bottomCenter,
          child: _content(context, mode),
        ),
      ),
    );
  }

  Widget _content(BuildContext context, _FooterMode mode) {
    final s = client.snapshot;
    switch (mode) {
      case _FooterMode.secure:
        return Row(mainAxisSize: MainAxisSize.min, children: [
          const SystemSymbol('lock.fill', size: 11, color: Palette.label3),
          const SizedBox(width: 6),
          Text(Strings.localOnly, style: systemFont(13, color: Palette.label3)),
        ]);
      case _FooterMode.addMac:
        return Padding(
          padding: const EdgeInsets.symmetric(horizontal: 32),
          child: FilledCapsuleButton(
            icon: const SystemSymbol('qrcode.viewfinder', size: 17, weight: SymbolWeight.semibold, color: Palette.white),
            text: Strings.addMac,
            onPressed: () => showAddMac(context, client),
          ),
        );
      case _FooterMode.request:
        final r = s.request!;
        return Padding(
          padding: const EdgeInsets.symmetric(horizontal: 32),
          child: Column(mainAxisSize: MainAxisSize.min, children: [
            if (s.confirmStyle == ConfirmStyle.swipe)
              // A swipe belongs to one request: if another one comes under the finger, it starts anew.
              SwipeToUnlock(
                key: ValueKey(r.id),
                enabled: s.armed,
                biometryHint: s.byFinger ? Strings.fingerWillBeAsked : Strings.biometryWillOpen(s.biometryName),
                biometrySymbol: s.biometrySymbol,
                feel: feel,
                onPull: (p) => pull.value = p,
                onConfirm: () => client.approve(r.id),
              )
            else
              FilledCapsuleButton(
                icon: SystemSymbol(s.biometrySymbol, size: 17, weight: SymbolWeight.semibold, color: Palette.white),
                text: Strings.unlock,
                onPressed: s.armed ? () => client.approve(r.id) : null,
              ),
            const SizedBox(height: 6),
            PlainTextButton(text: Strings.deny, onPressed: () => client.deny(r.id)),
          ]),
        );
      case _FooterMode.busy:
        return const SizedBox(height: 1);
      case _FooterMode.failure:
        final canRetry = s.failure?.canRetry ?? false;
        return Column(mainAxisSize: MainAxisSize.min, children: [
          if (canRetry) ...[
            TintedCapsuleButton(text: Strings.retry, onPressed: client.retry),
            const SizedBox(height: 4),
          ],
          PlainTextButton(text: canRetry ? Strings.cancel : Strings.close, onPressed: client.dismissFailure),
        ]);
    }
  }
}
