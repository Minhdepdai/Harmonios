@Component
export struct EnvGridCell {
  @Prop title: ResourceStr = '';
  @Prop detail: ResourceStr = '';
  @Prop ok: boolean = false;
  @Prop actionLabel: ResourceStr = '';
  @Prop canUpdate: boolean = false;
  onUpdate: () => void = () => {};

  build() {
    Column({ space: 6 }) {
      Row({ space: 6 }) {
        SymbolGlyph(this.ok ? $r('sys.symbol.checkmark_circle_fill') : $r('sys.symbol.exclamationmark_circle'))
          .fontSize(16)
          .fontColor([this.ok ? $r('app.color.status_success') : $r('app.color.status_warning')])
        Text(this.title)
          .fontSize(14)
          .fontWeight(FontWeight.Medium)
          .fontColor($r('app.color.text_primary'))
          .maxLines(1)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
          .layoutWeight(1)
      }
      .width('100%')
      .alignItems(VerticalAlign.Center)

      Text(this.detail)
        .fontSize(11.5)
        .fontColor($r('app.color.text_secondary'))
        .maxLines(1)
        .textOverflow({ overflow: TextOverflow.Ellipsis })
        .width('100%')

      Button(this.actionLabel)
        .width('100%')
        .height(30)
        .fontSize(12)
        .fontWeight(FontWeight.Medium)
        .fontColor(this.canUpdate ? $r('sys.color.ohos_id_color_emphasize') : $r('app.color.text_secondary'))
        .backgroundColor($r('app.color.card_background'))
        .borderRadius(9)
        .border({ width: 0.5, color: $r('app.color.border_subtle') })
        .enabled(this.canUpdate)
        .opacity(this.canUpdate ? 1 : 0.45)
        .margin({ top: 2 })
        .onClick(() => this.onUpdate())
    }
    .alignItems(HorizontalAlign.Start)
    .layoutWeight(1)
    .padding({ left: 12, right: 12, top: 11, bottom: 11 })
    .backgroundColor($r('app.color.inset_background'))
    .borderRadius(14)
  }
}
