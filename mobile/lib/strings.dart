/// Texts of the interface. Errors and the state of the connection come from the native side ready to show.
abstract final class Strings {
  static const settings = 'Настройки';
  static const myMacs = 'Мои Mac';
  static const noMacs = 'Нет сопряжённых Mac';
  static const addMac = 'Добавить Mac';
  static const done = 'Готово';
  static const ok = 'OK';
  static const close = 'Закрыть';
  static const cancel = 'Отмена';

  static const addMacTitle = 'Добавьте Mac';
  static const addMacHint = 'Откройте Unseal на Mac и отсканируйте QR-код';
  static const ready = 'Готов к разблокировке';
  static const waiting = 'Ожидаю запрос с Mac';
  static const unlockBitwarden = 'Разблокировать Bitwarden';
  static const unlocking = 'Разблокирую…';
  static const unlocked = 'Разблокировано';
  static const localOnly = 'Только локальная сеть · без облака';
  static const unlock = 'Разблокировать';
  static const deny = 'Отклонить';
  static const retry = 'Повторить';
  static const swipeToUnlock = 'Проведите для разблокировки';
  static const cannotWork = 'Unseal не может работать';

  static String biometryWillOpen(String name) => 'Откроется $name';
  static const fingerWillBeAsked = 'Затем приложите палец к сканеру';
  static String onMacs(int all, int online) => online > 0 ? '$all Mac · $online на связи' : '$all Mac';
  static String request(String account, String browser, String desktop, int more) =>
      '$account\n$browser на $desktop${more > 0 ? '\nЕщё запросов: $more' : ''}';
  static String confirmOn(String desktop) => 'Подтвердите разблокировку на $desktop';
  static String sendingTo(String desktop) => 'Отправляю ключ на $desktop';
  static String unlockedIn(String browser, String desktop) => 'Bitwarden в $browser на $desktop';

  static const confirmation = 'Подтверждение запроса';
  static const swipe = 'Свайп';
  static const button = 'Кнопка';
  static String biometryFollows(String name) => 'После свайпа или нажатия всегда открывается $name.';
  static const fingerFollows = 'После свайпа или нажатия всегда нужно приложить палец к сканеру.';

  static String paired(String date) => 'Сопряжён $date';
  static const name = 'Имя';
  static const pairedLabel = 'Сопряжён';
  static const key = 'Ключ';
  static const pairAgain = 'Нужно сопряжение заново: удалите этот Mac и добавьте снова.';
  static const removePairing = 'Удалить сопряжение';
  static const remove = 'Удалить';
  static String removeQuestion(String mac) => 'Удалить сопряжение с $mac?';
  static const removeNote = 'Если Mac сейчас доступен, ему будет отправлен unpair. Ключи на телефоне удаляются в любом случае.';

  static const pointCamera = 'Наведите камеру на QR на Mac (Unseal → Pair a phone)';
  static const connecting = 'Подключаюсь к Mac…';
  static const codeOnPhone = 'Код на телефоне';
  static const compareCodes = 'Сравните с кодом на Mac. Нажимайте «Совпадают», только если коды одинаковые.';
  static const codesMatch = 'Коды совпадают';
  static const codesDiffer = 'Не совпадают';
  static const confirmOnMac = 'Подтвердите сопряжение на Mac…';
}
