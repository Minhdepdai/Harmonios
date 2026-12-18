@Component
export struct CheckItemRow {
  @Prop title: ResourceStr = '';
  @Prop detail: ResourceStr = '';
  @Prop ok: boolean = false;

  build() {
    Row({ space: 12 }) {
      SymbolGlyph(this.ok ? $r('sys.symbol.checkmark_circle_fill') : $r('sys.symbol.exclamationmark_circle'))
        .fontSize(20)
        .fontColor([this.ok ? $r('app.color.status_success') : $r('app.color.status_warning')])
      Column({ space: 3 }) {
        Text(this.title)
          .fontSize(15)
          .fontWeight(FontWeight.Medium)
          .fontColor($r('app.color.text_primary'))
        Text(this.detail)
          .fontSize(12)
          .fontColor($r('app.color.text_secondary'))
          .maxLines(2)
          .textOverflow({ overflow: TextOverflow.Ellipsis })
      }
      .alignItems(HorizontalAlign.Start)
      .layoutWeight(1)
    }
    .width('100%')
    .padding({ top: 6, bottom: 6 })
  }
}

@Component
export struct SectionHeader {
  @Prop title: ResourceStr = '';
  @Prop trailing: ResourceStr = '';

  private hasTrailing(): boolean {
    if (typeof this.trailing === 'string') {
      return this.trailing.length > 0;
    }
    return true;
  }

  build() {
    Row() {
      Text(this.title)
        .fontSize(13)
        .fontWeight(FontWeight.Medium)
        .fontColor($r('app.color.text_secondary'))
      Blank()
      if (this.hasTrailing()) {
        Text(this.trailing)
          .fontSize(11.5)
          .fontFamily('monospace')
          .fontColor($r('app.color.text_secondary'))
      }
    }
    .width('100%')
    .padding({ left: 4, right: 4 })
  }
}
