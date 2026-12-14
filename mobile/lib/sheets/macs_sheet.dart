import 'package:cupertino_ui/cupertino_ui.dart';
import 'package:unseal_native/unseal_native.dart';

import '../strings.dart';
import '../theme.dart';
import 'add_mac_sheet.dart';
import 'sheet_widgets.dart';

Future<void> showMacs(BuildContext context, UnsealClient client) => showSheet(context, (_, scroll) => _MacsSheet(client, scroll));

class _MacsSheet extends StatelessWidget {
  const _MacsSheet(this.client, this.scroll);

  final UnsealClient client;
  final ScrollController scroll;

  @override
  Widget build(BuildContext context) => SheetPage(
        title: Strings.myMacs,
        scroll: scroll,
        leading: ToolbarButton.text(Strings.done, onPressed: () => closeSheet(context)),
        trailing: ToolbarButton.symbol('plus', label: Strings.addMac, onPressed: () => showAddMac(context, client)),
        child: ListenableBuilder(
          listenable: client,
          builder: (context, _) {
            final macs = client.snapshot.macs;
            return Section(rows: [
              for (final m in macs)
                SectionRow(
                  onPressed: () => Navigator.of(context).push(CupertinoPageRoute<void>(builder: (_) => _MacPage(client, m))),
                  child: Row(children: [
                    Expanded(
                      child: Column(crossAxisAlignment: CrossAxisAlignment.start, mainAxisSize: MainAxisSize.min, children: [
                        Text(m.name, style: systemFont(17, weight: FontWeight.w600)),
                        Text(Strings.paired(m.pairedShort), style: systemFont(12, color: Palette.label2)),
                      ]),
                    ),
                    const SystemSymbol('chevron.right', size: 13, weight: SymbolWeight.semibold, color: Palette.label3),
                  ]),
                ),
              if (macs.isEmpty) SectionRow(child: Text(Strings.noMacs, style: systemFont(17, color: Palette.label2))),
            ]);
          },
        ),
      );
}

class _MacPage extends StatelessWidget {
  const _MacPage(this.client, this.opened);

  final UnsealClient client;

  /// The Mac as it was when the page opened: it stays on screen while its record is being deleted.
  final MacInfo opened;

  @override
  Widget build(BuildContext context) => ListenableBuilder(
        listenable: client,
        builder: (context, _) {
          final mac = client.snapshot.macs.where((m) => m.id == opened.id).firstOrNull ?? opened;
          return SheetPage(
            title: mac.name,
            leading: ToolbarButton.symbol('chevron.left', label: Strings.myMacs, onPressed: () => Navigator.of(context).pop()),
            child: Section(rows: [
              ValueRow(name: Strings.name, value: mac.name),
              ValueRow(name: Strings.pairedLabel, value: mac.pairedLong),
              ValueRow(name: Strings.key, value: mac.keyKind),
              if (mac.needsRepair) SectionRow(child: Text(Strings.pairAgain, style: systemFont(17, color: Palette.orange))),
              SectionRow(onPressed: () => _ask(context, mac), child: Text(Strings.removePairing, style: systemFont(17, color: Palette.red))),
            ]),
          );
        },
      );

  Future<void> _ask(BuildContext context, MacInfo mac) async {
    final remove = await showCupertinoModalPopup<bool>(
      context: context,
      builder: (context) => CupertinoActionSheet(
        title: Text(Strings.removeQuestion(mac.name)),
        message: const Text(Strings.removeNote),
        actions: [CupertinoActionSheetAction(isDestructiveAction: true, onPressed: () => Navigator.pop(context, true), child: const Text(Strings.remove))],
        cancelButton: CupertinoActionSheetAction(onPressed: () => Navigator.pop(context), child: const Text(Strings.cancel)),
      ),
    );
    if (remove != true) return;
    client.removeMac(mac.id);
    if (context.mounted) Navigator.of(context).pop();
  }
}
