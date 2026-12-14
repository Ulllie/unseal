import 'package:flutter/widgets.dart';
import 'package:unseal_native/unseal_native.dart';

import '../strings.dart';
import '../theme.dart';
import 'sheet_widgets.dart';

Future<void> showSettings(BuildContext context, UnsealClient client) => showSheet(context, (_, scroll) => _SettingsSheet(client, scroll));

class _SettingsSheet extends StatelessWidget {
  const _SettingsSheet(this.client, this.scroll);

  final UnsealClient client;
  final ScrollController scroll;

  @override
  Widget build(BuildContext context) => SheetPage(
        title: Strings.settings,
        scroll: scroll,
        trailing: ToolbarButton.text(Strings.done, prominent: true, onPressed: () => closeSheet(context)),
        child: ListenableBuilder(
          listenable: client,
          builder: (context, _) => Section(
            header: Strings.confirmation,
            footer: client.snapshot.byFinger ? Strings.fingerFollows : Strings.biometryFollows(client.snapshot.biometryName),
            rows: [
              _choice(ConfirmStyle.swipe, 'arrow.right.circle', Strings.swipe),
              _choice(ConfirmStyle.button, 'hand.tap', Strings.button),
            ],
          ),
        ),
      );

  Widget _choice(ConfirmStyle style, String symbol, String title) {
    final selected = client.snapshot.confirmStyle == style;
    return SectionRow(
      onPressed: () => client.setConfirmStyle(style),
      selected: selected,
      child: Row(children: [
        SizedBox(width: 28, child: Center(child: SystemSymbol(symbol, size: 19, color: Palette.blue))),
        const SizedBox(width: 12),
        Expanded(child: Text(title, style: systemFont(17))),
        if (selected) const SystemSymbol('checkmark', size: 17, weight: SymbolWeight.semibold, color: Palette.blue),
      ]),
    );
  }
}
