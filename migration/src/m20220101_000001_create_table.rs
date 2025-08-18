use sea_orm_migration::{
    prelude::{extension::postgres::Type, *},
    schema::*,
    sea_orm::{EnumIter, Iterable, Statement},
};

#[derive(DeriveMigrationName)]
pub struct Migration;

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table(Users::Table)
                    .if_not_exists()
                    .col(uuid(Users::Id).primary_key())
                    .to_owned(),
            )
            .await?;

        manager
            .create_type(
                Type::create()
                    .as_enum(DataTypes)
                    .values(DataTypesVariants::iter())
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Collections::Table)
                    .if_not_exists()
                    .col(
                        uuid(Collections::Id)
                            .primary_key()
                            .default(Expr::cust("gen_random_uuid()")),
                    )
                    .col(uuid(Collections::CreatedBy).not_null())
                    .col(string(Collections::Name).not_null().unique_key().to_owned())
                    .col(date_time(Collections::CreatedAt).default(Expr::current_timestamp()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-collections-created_by")
                            .from(Collections::Table, Collections::CreatedBy)
                            .to(Users::Table, Users::Id),
                    )
                    .to_owned(),
            )
            .await?;

        manager.get_connection()
            .execute(
                Statement::from_sql_and_values(manager.get_database_backend(), 
                r#"CREATE INDEX "idx-collections-full-text" ON "collections" USING gin(to_tsvector('english', name))"#, vec![])
            ).await?;

        manager
            .create_table(
                Table::create()
                    .table(Fields::Table)
                    .if_not_exists()
                    .col(
                        uuid(Fields::Id)
                            .primary_key()
                            .default(Expr::cust("gen_random_uuid()")),
                    )
                    .col(uuid(Fields::CollectionId).not_null())
                    .col(string(Fields::Name).not_null())
                    .col(enumeration(
                        Fields::DataType,
                        DataTypes,
                        DataTypesVariants::iter(),
                    ))
                    .col(date_time(Fields::CreatedAt).default(Expr::current_timestamp()))
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-fields-collection_id")
                            .from(Fields::Table, Fields::CollectionId)
                            .to(Collections::Table, Collections::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .index(
                        Index::create()
                            .name("idx-fields-unique-name-collection_id")
                            .unique()
                            .col(Fields::Name)
                            .col(Fields::CollectionId),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .create_table(
                Table::create()
                    .table(Entries::Table)
                    .if_not_exists()
                    .col(
                        uuid(Entries::Id)
                            .primary_key().default(Expr::cust("gen_random_uuid()"))
                           ,
                    )
                    .col(date_time(Entries::CreatedAt).default(Expr::current_timestamp()))
                    .col(uuid(Entries::CreatedBy).not_null())
                    .col(uuid(Entries::CollectionId).not_null())
                    .col(string(Entries::Name).not_null())
            
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entries-created_by")
                            .from(Entries::Table, Entries::CreatedBy)
                            .to(Users::Table, Users::Id),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entries-collection_id")
                            .from(Entries::Table, Entries::CollectionId)
                            .to(Collections::Table, Collections::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .index(
                        Index::create()
                            .name("idx-entries-unique-collection_id-id")
                            .unique()
                            .col(Entries::CollectionId)
                            .col(Entries::Name),
                    )
                    .to_owned(),
            )
            .await?;

        manager.
            create_table(
                Table::create()
                    .table(EntryRelationValues::Table)
                    .if_not_exists()
                    .col(
                        uuid(EntryRelationValues::FromEntryId).not_null()
                    )
                    .col(uuid(EntryRelationValues::FieldId).not_null())
                    .col(uuid(EntryRelationValues::ToEntryId).not_null())
                    .col(date_time(EntryRelationValues::CreatedAt).default(Expr::current_timestamp()))
                    .primary_key(
                        Index::create()
                            .col(EntryRelationValues::FromEntryId)
                            .col(EntryRelationValues::FieldId)
                            .col(EntryRelationValues::ToEntryId),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entry_relations-from_entry_id")
                            .from(EntryRelationValues::Table, EntryRelationValues::FromEntryId)
                            .to(Entries::Table, Entries::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entry_relations-field_id")
                            .from(EntryRelationValues::Table, EntryRelationValues::FieldId)
                            .to(Fields::Table, Fields::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entry_relations-to_entry_id")
                            .from(EntryRelationValues::Table, EntryRelationValues::ToEntryId)
                            .to(Entries::Table, Entries::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            ).await?;

        manager
            .create_table(
                Table::create()
                    .table(EntryTypstTextValues::Table)
                    .if_not_exists()
                    .col(
                        uuid(EntryTypstTextValues::EntryId)
                            .not_null(),
                    )
                    .col(uuid(EntryTypstTextValues::FieldId).not_null())
                    .col(date_time(EntryTypstTextValues::CreatedAt).default(Expr::current_timestamp()))
                    .col(string(EntryTypstTextValues::Raw).not_null())
                    .col(string(EntryTypstTextValues::Rendered).not_null())
                    .primary_key(
                        Index::create()
                            .col(EntryTypstTextValues::EntryId)
                            .col(EntryTypstTextValues::FieldId),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entry_typst_texts-entry_id")
                            .from(EntryTypstTextValues::Table, EntryTypstTextValues::EntryId)
                            .to(Entries::Table, Entries::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .foreign_key(
                        ForeignKey::create()
                            .name("fk-entry_typst_texts-field_id")
                            .from(EntryTypstTextValues::Table, EntryTypstTextValues::FieldId)
                            .to(Fields::Table, Fields::Id)
                            .on_delete(ForeignKeyAction::Cascade)
                            .on_update(ForeignKeyAction::Cascade),
                    )
                    .to_owned(),
            )
            .await?;

        manager
            .get_connection()
            .execute(
                Statement::from_sql_and_values(
                    manager.get_database_backend(),
                    r#"CREATE INDEX "idx-entry_typst_texts-full-text" ON "entry_typst_text_values" USING gin(to_tsvector('english', raw))"#,
                    vec![],
                ),
            )
            .await?;

        manager.create_table(
            Table::create()
                .table(EntryTextValues::Table)
                .if_not_exists()
                .col(
                    uuid(EntryTextValues::EntryId)
                        .not_null(),
                )
                .col(uuid(EntryTextValues::FieldId).not_null())
                .col(date_time(EntryTextValues::CreatedAt).default(Expr::current_timestamp()))
                .col(string_null(EntryTextValues::Value))
                .primary_key(
                    Index::create()
                        .col(EntryTextValues::EntryId)
                        .col(EntryTextValues::FieldId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_texts-entry_id")
                        .from(EntryTextValues::Table, EntryTextValues::EntryId)
                        .to(Entries::Table, Entries::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_texts-field_id")
                        .from(EntryTextValues::Table, EntryTextValues::FieldId)
                        .to(Fields::Table, Fields::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        ).await?;

        manager
            .get_connection()
            .execute(
                Statement::from_sql_and_values(
                    manager.get_database_backend(),
                    r#"CREATE INDEX "idx-entry_text_values-full-text" ON "entry_text_values" USING gin(to_tsvector('english', value))"#,
                    vec![],
                ),
            )
            .await?;

        manager.create_table(
            Table::create()
                .table(EntryBooleanValues::Table)
                .if_not_exists()
                .col(
                    uuid(EntryBooleanValues::EntryId)
                        .not_null(),
                )
                .col(uuid(EntryBooleanValues::FieldId).not_null())
                .col(date_time(EntryBooleanValues::CreatedAt).default(Expr::current_timestamp()))
                .col(boolean_null(EntryBooleanValues::Value))
                .primary_key(
                    Index::create()
                        .col(EntryBooleanValues::EntryId)
                        .col(EntryBooleanValues::FieldId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_booleans-entry_id")
                        .from(EntryBooleanValues::Table, EntryBooleanValues::EntryId)
                        .to(Entries::Table, Entries::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_booleans-field_id")
                        .from(EntryBooleanValues::Table, EntryBooleanValues::FieldId)
                        .to(Fields::Table, Fields::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        ).await?;

        manager.create_table(
            Table::create()
                .table(EntryNumberValues::Table)
                .if_not_exists()
                .col(
                    uuid(EntryNumberValues::EntryId)
                        .not_null(),
                )
                .col(uuid(EntryNumberValues::FieldId).not_null())
                .col(date_time(EntryNumberValues::CreatedAt).default(Expr::current_timestamp()))
                .col(double_null(EntryNumberValues::Value))
                .primary_key(
                    Index::create()
                        .col(EntryNumberValues::EntryId)
                        .col(EntryNumberValues::FieldId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_numbers-entry_id")
                        .from(EntryNumberValues::Table, EntryNumberValues::EntryId)
                        .to(Entries::Table, Entries::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_numbers-field_id")
                        .from(EntryNumberValues::Table, EntryNumberValues::FieldId)
                        .to(Fields::Table, Fields::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        ).await?;

        manager.create_table(
            Table::create()
                .table(EntryDateTimeValues::Table)
                .if_not_exists()
                .col(
                    uuid(EntryDateTimeValues::EntryId)
                        .not_null(),
                )
                .col(uuid(EntryDateTimeValues::FieldId).not_null())
                .col(date_time(EntryDateTimeValues::CreatedAt).default(Expr::current_timestamp()))
                .col(date_time_null(EntryDateTimeValues::Value))
                .primary_key(
                    Index::create()
                        .col(EntryDateTimeValues::EntryId)
                        .col(EntryDateTimeValues::FieldId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_datetimes-entry_id")
                        .from(EntryDateTimeValues::Table, EntryDateTimeValues::EntryId)
                        .to(Entries::Table, Entries::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_datetimes-field_id")
                        .from(EntryDateTimeValues::Table, EntryDateTimeValues::FieldId)
                        .to(Fields::Table, Fields::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        ).await?;

        manager.create_table(
            Table::create()
                .table(EntryObjectValues::Table)
                .if_not_exists()
                .col(
                    uuid(EntryObjectValues::EntryId)
                        .not_null(),
                )
                .col(uuid(EntryObjectValues::FieldId).not_null())
                .col(date_time(EntryObjectValues::CreatedAt).default(Expr::current_timestamp()))
                .col(json_binary(EntryObjectValues::Value))
                .primary_key(
                    Index::create()
                        .col(EntryObjectValues::EntryId)
                        .col(EntryObjectValues::FieldId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_objects-entry_id")
                        .from(EntryObjectValues::Table, EntryObjectValues::EntryId)
                        .to(Entries::Table, Entries::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_objects-field_id")
                        .from(EntryObjectValues::Table, EntryObjectValues::FieldId)
                        .to(Fields::Table, Fields::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        ).await?;

        manager.create_table(
            Table::create()
                .table(EntryTextListValues::Table)
                .if_not_exists()
                .col(
                    uuid(EntryTextListValues::EntryId)
                        .not_null(),
                )
                .col(uuid(EntryTextListValues::FieldId).not_null())
                .col(date_time(EntryTextListValues::CreatedAt).default(Expr::current_timestamp()))
                .col(array_null(EntryTextListValues::Value, ColumnType::Text))
                .primary_key(
                    Index::create()
                        .col(EntryTextListValues::EntryId)
                        .col(EntryTextListValues::FieldId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_text_lists-entry_id")
                        .from(EntryTextListValues::Table, EntryTextListValues::EntryId)
                        .to(Entries::Table, Entries::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_text_lists-field_id")
                        .from(EntryTextListValues::Table, EntryTextListValues::FieldId)
                        .to(Fields::Table, Fields::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        ).await?;

        manager.create_table(
            Table::create()
                .table(EntryNumberListValues::Table)
                .if_not_exists()
                .col(
                    uuid(EntryNumberListValues::EntryId)
                        .not_null(),
                )
                .col(uuid(EntryNumberListValues::FieldId).not_null())
                .col(date_time(EntryNumberListValues::CreatedAt).default(Expr::current_timestamp()))
                .col(array_null(EntryNumberListValues::Value, ColumnType::Double))
                .primary_key(
                    Index::create()
                        .col(EntryNumberListValues::EntryId)
                        .col(EntryNumberListValues::FieldId),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_number_lists-entry_id")
                        .from(EntryNumberListValues::Table, EntryNumberListValues::EntryId)
                        .to(Entries::Table, Entries::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .foreign_key(
                    ForeignKey::create()
                        .name("fk-entry_number_lists-field_id")
                        .from(EntryNumberListValues::Table, EntryNumberListValues::FieldId)
                        .to(Fields::Table, Fields::Id)
                        .on_delete(ForeignKeyAction::Cascade)
                        .on_update(ForeignKeyAction::Cascade),
                )
                .to_owned(),
        ).await?;

        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {

        manager
            .drop_table(Table::drop().table(Entries::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Fields::Table).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Collections::Table).to_owned())
            .await?;
        manager
            .drop_type(Type::drop().name(DataTypes).to_owned())
            .await?;
        manager
            .drop_table(Table::drop().table(Users::Table).to_owned())
            .await?;

        Ok(())
    }
}

#[derive(DeriveIden)]
enum Users {
    Id,
    Table,
}

#[derive(DeriveIden)]
enum Collections {
    Id,
    Table,
    CreatedBy,
    Name,
    CreatedAt,
}

#[derive(DeriveIden)]
struct DataTypes;

#[derive(DeriveIden, EnumIter)]
enum DataTypesVariants {
    Text,
    TypstText,
    Boolean,
    Number,
    Relation,
    DateTime,
    TextList,
    NumberList,
    Object
}

#[derive(DeriveIden)]
enum Fields {
    Id,
    Table,
    CollectionId,
    Name,
    DataType,
    CreatedAt,
}

#[derive(DeriveIden)]
enum Entries {
    Id,
    Table,
    Name,
    CreatedAt,
    CreatedBy,
    CollectionId
}
/*
#[derive(DeriveIden)]
enum EntryPrimitiveFields {
    Id,
    Table,
    EntryId,
    FieldId,
    Value,
    CreatedAt,
}*/

#[derive(DeriveIden)]
enum EntryRelationValues {
    Table,
    FromEntryId,
    FieldId,
    ToEntryId,
    CreatedAt,
}

#[derive(DeriveIden)]
enum EntryTypstTextValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Raw,
    Rendered,
}

#[derive(DeriveIden)]
enum EntryTextValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Value,
}

#[derive(DeriveIden)]
enum EntryBooleanValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Value,
}

#[derive(DeriveIden)]
enum EntryNumberValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Value,
}

#[derive(DeriveIden)]
enum EntryDateTimeValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Value,
}

#[derive(DeriveIden)]
enum EntryObjectValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Value,
}

#[derive(DeriveIden)]
enum EntryTextListValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Value,
}

#[derive(DeriveIden)]
enum EntryNumberListValues {
    Table,
    EntryId,
    FieldId,
    CreatedAt,
    Value,
}