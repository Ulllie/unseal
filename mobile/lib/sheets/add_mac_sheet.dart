import 'package:cupertino_ui/cupertino_ui.dart';
import 'package:unseal_native/unseal_native.dart';

import '../strings.dart';
import '../theme.dart';
import '../widgets/buttons.dart';
import 'sheet_widgets.dart';

/// Closing the sheet in any way ends a pairing that is not finished.
Future<void> showAddMac(BuildContext context, UnsealClient client) async {
  await showSheet(context, (_, _) => _AddMacSheet(client), camera: true);
  client.cancelPairing();
}

class _AddMacSheet extends StatefulWidget {
  const _AddMacSheet(this.client);

  final UnsealClient client;

  @override
  State<_AddMacSheet> createState() => _AddMacSheetState();
}

class _AddMacSheetState extends State<_AddMacSheet> {
  late PairInfo _pairing = widget.client.snapshot.pairing;
  ModalRoute<Object?>? _sheet;

  @override
  void initState() {
    super.initState();
    widget.client.addListener(_changed);
  }

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // This page has a navigator of its own inside the sheet.
    _sheet = ModalRoute.of(Navigator.of(context).context);
  }

  @override
  void dispose() {
    widget.client.removeListener(_changed);
    // The camera works until the sheet is gone and may have read a code on the way out.
    widget.client.cancelPairing();
    super.dispose();
  }

  void _changed() {
    // On its way out the sheet keeps its last picture. With the scanner back in it, the code that is still on the
    // screen of the Mac would begin a pairing nobody sees.
    if (!(_sheet?.isActive ?? false)) return;
    final now = widget.client.snapshot.pairing;
    final added = _pairing.phase == PairPhase.waitingForMac && now.phase == PairPhase.idle;
    if (added) return closeSheet(context);
    setState(() => _pairing = now);
  }

  @override
  Widget build(BuildContext context) => SheetPage(
        title: Strings.addMac,
        child: Padding(padding: const EdgeInsets.all(16), child: _content(_pairing)),
      );

  Widget _content(PairInfo p) {
    const gap = SizedBox(height: 20);
    Widget centered(List<Widget> children) => Center(
          child: SingleChildScrollView(child: Column(mainAxisSize: MainAxisSize.min, children: children)),
        );
    Widget progress(String text) => centered([
          const CupertinoActivityIndicator(),
          const SizedBox(height: 8),
          Text(text, textAlign: TextAlign.center, style: systemFont(17, color: Palette.label2)),
        ]);

    switch (p.phase) {
      case PairPhase.idle:
        return Column(children: [
          const Expanded(
            child: ClipRRect(
              borderRadius: BorderRadius.all(Radius.circular(12)),
              child: QrScanner(),
            ),
          ),
          gap,
          Text(Strings.pointCamera, textAlign: TextAlign.center, style: systemFont(13, color: Palette.label2)),
        ]);
      case PairPhase.connecting:
        return progress(Strings.connecting);
      case PairPhase.waitingForMac:
        return progress(Strings.confirmOnMac);
      case PairPhase.compareCodes:
        final note = p.note;
        final noteColor = p.noteIsSerious ? Palette.orange : Palette.label2;
        return centered([
          Text(Strings.codeOnPhone, style: systemFont(17, color: Palette.label2)),
          gap,
          Text(p.code ?? '', style: codeFont(48)),
          gap,
          Text(Strings.compareCodes, textAlign: TextAlign.center, style: systemFont(17)),
          if (note != null) ...[
            gap,
            Row(mainAxisSize: MainAxisSize.min, children: [
              SystemSymbol(p.noteIsSerious ? 'exclamationmark.triangle.fill' : 'arrow.triangle.2.circlepath', size: 13, color: noteColor),
              const SizedBox(width: 8),
              Flexible(child: Text(note, style: systemFont(13, color: noteColor))),
            ]),
          ],
          gap,
          _Prominent(text: Strings.codesMatch, onPressed: widget.client.confirmCodes),
          gap,
          _Link(text: Strings.codesDiffer, color: Palette.red, onPressed: () => closeSheet(context)),
        ]);
      case PairPhase.failed:
        return centered([
          const SystemSymbol('exclamationmark.triangle', size: 34, color: Palette.orange),
          gap,
          Text(p.error ?? '', textAlign: TextAlign.center, style: systemFont(17)),
          gap,
          _Link(text: Strings.close, color: Palette.blue, onPressed: () => closeSheet(context)),
        ]);
    }
  }
}

class _Prominent extends StatelessWidget {
  const _Prominent({required this.text, required this.onPressed});

  final String text;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) => Pressable(
        onPressed: onPressed,
        builder: (context, p) => Opacity(
          opacity: (1 - 0.25 * p).clamp(0, 1),
          child: DecoratedBox(
            decoration: const ShapeDecoration(color: Palette.blue, shape: StadiumBorder()),
            child: Padding(padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 7), child: Text(text, style: systemFont(17))),
          ),
        ),
      );
}

class _Link extends StatelessWidget {
  const _Link({required this.text, required this.color, required this.onPressed});

  final String text;
  final Color color;
  final VoidCallback onPressed;

  @override
  Widget build(BuildContext context) =>
      Pressable(onPressed: onPressed, animated: false, builder: (context, p) => Opacity(opacity: 1 - 0.7 * p, child: Text(text, style: systemFont(17, color: color))));
}
